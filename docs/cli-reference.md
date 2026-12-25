# CLI Reference

The `openkart` executable is a native Rust command-line tool. It manages the
persistent YAML config, discovers assets in a user-supplied local `Data`
directory, resolves selectors to asset IDs, and starts either a native desktop
race or a deterministic headless run.

## Synopsis

```text
openkart [--config <PATH>] session [--events-v1 <PIPE> [--events-scope lifecycle|drive] [--events-extra <TOPIC>]... [--events-hz <TOPIC=N>]... [--control-v1 <ENDPOINT> [--input-v1 <ENDPOINT>]]] [--preview-v1 <ENDPOINT>] [OPTIONS]
openkart [--config <PATH>] run [OPTIONS]
openkart [--config <PATH>] [OPTIONS]                  # shorthand for `run`
openkart [--config <PATH>] list <tracks|karts|characters|equipment> [OPTIONS]
openkart [--config <PATH>] profile <init|show> [OPTIONS]
openkart [--config <PATH>] profile edit (--profile <FILE> | --default-profile) [OPTIONS]
openkart [--config <PATH>] profile use (--profile <FILE> | --clear) [--dry-run]
openkart [--config <PATH>] tune show [OPTIONS]
openkart [--config <PATH>] config init (--client <PATH> | --content <PATH>) [OPTIONS]
openkart [--config <PATH>] config show
openkart [--config <PATH>] config path
openkart skills get [--stub | --topic <TOPIC>]
openkart skills install [--harness <NAME>] [--project]
openkart skills install <SKILLS_DIR>
openkart schema [--command <DOTTED_PATH> | --protocol <NAME/MAJOR>] [--json]
openkart api catalog pack --client <DIR> --region <REGION>
openkart api catalog list --client <DIR> --region <REGION> --kind <KIND> [--category <KEY>] [--search <QUERY>] [--limit <N>] [--offset <N>]
openkart api catalog export --client <DIR> --region <REGION> --kind <KIND>... [--category <KEY>] [--search <QUERY>] [--limit <N>] [--cursor <TOKEN>]
openkart api catalog tuning --client <DIR> --region <REGION> --kart-id <ID> --kart-item-id <ROW> --section <SECTION>
openkart api tune compile --client <DIR> --region <REGION> --input <FILE|->
openkart api config read --config <FILE>
openkart api config create --config <FILE> --input <FILE|-> [--dry-run]
openkart api config set-profile --config <FILE> (--profile <FILE> | --clear) [--if-revision <REV>] [--dry-run]
openkart api profile read --profile <FILE> [--json]
openkart api profile create --profile <FILE> --input <FILE|-> [--dry-run]
openkart api profile patch --profile <FILE> --input <FILE|-> [--if-revision <REV>] [--dry-run]
openkart config set --config <ABS> [--set PATH=JSON]... [--unset PATH]... [--dry-run] [--if-revision REV] [--json]
openkart api config patch --config <ABS> --input <FILE|-> [--dry-run] [--if-revision REV]
openkart run --dry-run [OPTIONS]
openkart run --plan <FILE|-> (--client DIR | --content DIR)
openkart share make [OPTIONS]
openkart share decode TOKEN
openkart api race plan (--client DIR | --content DIR) --region REGION --input <FILE|->
openkart api race simulate (--client DIR | --content DIR) --input <FILE|-> --ticks N
openkart api race capture (--client DIR | --content DIR) --input <FILE|-> --screenshot ABS
openkart api share encode --input <FILE|->
openkart api share decode --input <FILE|->
openkart api render preview (--client DIR | --content DIR) --region REGION --kind kart|character|track --id ID [--kart-item-id ROW] --size WxH --output ABS.png
openkart replay play FILE (--client DIR | --content DIR) [--region REGION] [--at-ms N] [--rate R] [--view chase|overview] [--vsync on|off]
openkart session --replay FILE (--client DIR | --content DIR) [--region REGION] [--at-ms N] [--rate R] [--view chase|overview]
openkart api replay inspect --file FILE
openkart api replay sample --file FILE --at-ms N [--rider INDEX]
openkart --help
openkart --version
```

A race session needs an [event pipe](session.md), a [GPU preview endpoint](preview.md)
or both. Each output uses its own transport. See [viewers](viewers.md) for
windowless hosted races, the garage, single PNGs and read-only replay.
Desktop control requires events and defaults records to `off`. External
driving requires control. See [session channels](session.md#desktop-control-and-input).

Only `run` and its shorthand accept the direct room options `--connect`,
`--invite`, `--pin` and `--rules`. `share make` rejects
`--local-player`, `--headless`, `--ticks`, `--vsync`, `--screenshot` and `--plan`.
For an isolated race, use `--one-shot` with `run`, `session` or `share make`.
Supply exactly one of `--client DIR` and `--content DIR`. Omit `--config` in every position.

`session` rejects `--screenshot`, `--plan` and the direct room options.
Use `session --local-player` only for a live desktop time trial. Replay,
showroom and hosted sessions cannot use the second keyboard driver.
External input (`--input-v1`) takes over driving and also excludes `--local-player`.

For player commands, `--config <PATH>` is a global option and may appear before or after a
subcommand. `openkart` with no arguments prints help and exits with the clap
usage code.

Use `profile use` to switch the default without rebuilding the YAML. The
config must already exist. The command validates the specified profile,
stores an absolute path and preserves unrelated bytes. Use `--clear` to
remove the reference. Preview with `--dry-run`. Edit the top-level
`profile` key manually for unsupported layouts such as anchors, flow
mappings or multi-document YAML.

## Static content v1

On Unix, select a [loose package or an OKRM/OKPK release](content-v1/README.md)
with `--content DIR` or the YAML key `content`. The player uses the same
configuration, profiles and record policy for both resource providers. Combining `--client` with `--content` is an argument error.

```text
openkart content validate DIR
openkart list tracks|karts|characters --content DIR [--region REGION] [--search QUERY] [--json]
openkart run --dry-run --content DIR [SELECTION]
openkart run --content DIR [SELECTION] [--local-player] [--width W --height H] [--windowed|--fullscreen] [--vsync on|off] [--screenshot FILE]
openkart run --content DIR --headless [--ticks N] [SELECTION]
openkart run --content DIR --track ID --kart ID --character ID --connect IP:PORT --invite FILE --pin HEX
SELECTION = [--track ID] [--kart ID] [--character ID] [--laps 1..99]
```

`content validate` checks the complete loose tree and emits a JSON report or
a [machine error](content-v1/interfaces.md#diagnostics). Use
`openkart-content-tools pack DIR --output NEW_DIR` and
`openkart-content-tools verify DIR` for packed releases.

Mount up to 16 exact leaf packages under `deps/<packageId>/`.
Use qualified IDs or short IDs unique within the kind. Each omitted selector chooses the first
qualified ID in byte order. Laps default to the selected track. `run --dry-run`
validates gameplay inputs and the starting grid, including the second slot with
`--local-player`. It skips media decoding and verifies all leaf pins.
The headless script applies fixed throttle for up to 300 ticks by default.
Use standard speed and the modern era (auto by default). Both time attack
and infinite boost are available. Solo desktop races support personal
bests, ghosts and KSV export. Use `--records off` for a disposable run.
Plans require qualified IDs and an explicit resource binding. The v1 schema
has no equipment, tuning, story or item tables. The summary reports the effective
modern era and qualified IDs. The desktop race loads the selected scenery,
vehicle, rider and optional media from the same collection snapshot. It
uses a procedural HUD. Use `--screenshot` to save the first frame to a new PNG file and exit.

For a [direct room](content-v1/interfaces.md#direct-rooms-and-recording),
use the authored lap count. Use `--rules FILE` on all peers to select
per-seat karts, characters, contact or teams. Omit `--laps`, `--screenshot`, `--local-player`
and `--headless`. The host and clients may mix loose and packed collections.

For two local drivers, run `openkart run --content DIR --local-player`.
Both drivers use the selected kart and character. Two free slots must fit
the kart with clearance on the road. The desktop checks both before racing. The karts can collide. P1 uses the default controls
on the left and P2 uses the [numeric keypad](../README.md) on the right.
Each half has its own chase camera, lap timer, speed, boost gauge and
driving cues. Your minimap shows you in gold and the other kart in white.
The first finisher's time appears only on their side while the other
driver keeps racing. Esc pauses both drivers while either is racing.
Press Esc again to resume, or choose Retry or Leave from the pause menu.
Once both drivers finish, the results show both times and ranks. Press
Enter to retry or Esc to exit. Holding Esc while resuming will not dismiss
the results. The JSON summary lists
`ranks` in starting order. This option excludes headless runs. Include it in the dry run to validate the grid.

## Agent skill

Run `openkart skills get` to print the Markdown guide bundled with this
executable. It covers race checks, automation, safe file edits and replays.
The command works offline without a config or resource pack.

Run `openkart skills install` in a terminal. Choose one or more numbered
destinations, e.g. `1,2` for the shared directory and Claude Code. Press
Enter without a selection to cancel. The menu shows preset paths even for
agents you haven't installed. OpenKart prints each successful file path.
Invalid input writes nothing. Installations are independent, so a conflict
leaves other successful selections in place and the command exits nonzero.

For scripts, pass one `--harness` or a literal directory to bypass the menu.
When any standard stream is redirected or `CI` is set, omitting both selects
only `codex`. By default this writes to the shared user directory, which Pi
and DeepSeek Harness also read. Choose Claude Code and WorkBuddy separately.
Use `--project` for project scope with either the menu or a named agent.

```sh
openkart skills install --harness claude
openkart skills install --project
openkart skills install --project --harness pi
openkart skills install "custom directory/skills"
```

| `--harness` | User directory (default scope) | `--project` under the current directory |
|---|---|---|
| [`codex`](https://developers.openai.com/codex/skills/) (noninteractive default) | `~/.agents/skills` | `.agents/skills` |
| [`claude`](https://code.claude.com/docs/en/skills) (Claude Code) | `~/.claude/skills` | `.claude/skills` |
| [`pi`](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/docs/configuration.md) | `~/.pi/agent/skills` | `.pi/skills` |
| [`deepseek`](https://github.com/deepseek-ai/deepseek-harness/blob/master/docs/subsystems/skills.md) (DeepSeek Harness) | `~/.dsh/skills` | `.dsh/skills` |
| `workbuddy` | [`~/.workbuddy/skills`](https://www.workbuddy.cn/docs/workbuddy/From-Beginner-to-Expert-Guide/FAQ) | [`.codebuddy/skills`](https://www.codebuddy.cn/docs/workbuddy/From-Beginner-to-Expert-Guide/Function-Description/Project) for local code projects |

Run `--project` from the project root. In a Git subdirectory, the shared
preset still writes to that subdirectory's `.agents/skills`. Codex and Pi
(in a trusted project) can discover it there. DeepSeek Harness reads project
skills only at the nearest Git root, for both `.agents` and `.dsh`.
The dedicated `--harness deepseek --project` preset reports that root and
stops if run below it. No project preset writes above the current directory.
Outside Git, use the working directory where you start the harness.

User presets require an absolute `HOME` on Unix or `USERPROFILE` on Windows.
If the latter is missing or empty, OpenKart will not guess from `HOME`.
For Claude, Pi and DeepSeek, an absolute `CLAUDE_CONFIG_DIR`,
`PI_CODING_AGENT_DIR` or `DSH_HOME` respectively replaces the agent's
user directory above the `skills` folder. For other layouts pass a literal
skills directory alone, relative or absolute. This works without a home
directory, as does `--project`. Missing directories are created. Use the
explicit path for intentionally linked directories.

### Check which skill loads

Reload skills or start a new session and check which `openkart` the agent
lists. An existing copy may take priority even after a successful install.

- Codex scans `.agents/skills` up to the repository root. Several copies
  can appear together, including older skills under `~/.codex/skills`.
- Claude Code uses enterprise, then personal, then project skills. Select
  Claude Code explicitly in the menu to install under `.claude`.
- [Pi](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/docs/skills.md)
  keeps the first copy found. In Pi 1.11, a trusted working directory's
  `.pi` skill won over the user copies, and the user's Pi directory won
  over the shared user directory. Project skills require trust. Pi can also
  find ancestor `.agents/skills` directories up to the repository root.
- DeepSeek Harness checks project `.dsh`, project `.agents`, custom paths,
  user `.dsh`, then user `.agents`. If you redirected
  [the shared user directory](https://github.com/deepseek-ai/deepseek-harness/blob/master/packages/skill/skill-filesystem/src/index.ts)
  with `DSH_AGENTS_HOME`, choose DeepSeek Harness or use an explicit path.
- WorkBuddy gives local code project skills priority over user skills.
  The user preset writes to the documented storage directory. Automatic
  activation of a manually copied skill is unverified. Check installed
  skills, [upload the skill](https://www.codebuddy.cn/docs/workbuddy/From-Beginner-to-Expert-Guide/Function-Description/Skills-Market)
  if missing, and enable it.

### Skill upgrades

The installer writes `openkart/SKILL.md` and topic pages under
`openkart/references/`. Keep the directory together when copying or uploading
the skill. The entry points to the relevant pages for each task.

- `openkart skills get --stub` prints the exact entry file.
- `openkart skills get --topic index` generates a Markdown index of all public
  command paths, workflow topics and summaries from this build. The installed
  copy is `references/index.md`. Use a dotted path with `openkart schema --command run`
  or `openkart schema --command api.catalog.list` to read the command's
  `summary` and each parameter's `description` alongside its constraints.
- `openkart skills get --topic race` prints just the race page. Workflow topics are
  `catalog`, `race`, `tuning`, `profile`, `replay`, `multiplayer`, `advanced` and
  `troubleshooting`.
- `openkart skills get` still prints the complete guide for older entries.
  It combines the entry instructions and the same pages from the active binary.

Updating the executable updates these commands. It leaves installed files
alone. Repeat the install command to add missing files. Identical files stay
untouched. If any bundled file differs, the installer reports the conflict
before adding files to that destination. Compare with the command shown in
the error. To migrate a single-file installation or keep local edits, move
the existing `openkart` directory outside the skills search path, install
again and merge your changes. Reload the agent's skills.

For older builds check `openkart skills install --help`. The 5.2.0 release
requires an explicit directory. To uninstall, remove only the installed entry
and reference pages, preserving any unrelated files.

## Local catalog and garage

Machine catalog and tuning commands require an explicit Data directory and
one of `cn`, `kr`, `tw`, `en`, `zz`. They never load YAML, personal records or
saved searches. Success writes a single JSON value and newline to stdout.
Read the [stream and error rules](#offline-machine-protocol) below.

- `pack` opens the pack once. The resulting `openkart.catalog-pack/1` has
  `region`, `catalogRevision`, `speeds`, `defaultSpeed`, desktop solo `modes`,
  public `eras`, `defaultEra`, `eraBySpeed` and unfiltered `counts` by kind and equipment category.
  Empty speeds have a null default. A listed era may still need additional
  resources. Race compatibility depends on the actual combination.
- `list` returns `openkart.catalog-list/1`. Choose `tracks`, `karts`, `characters`
  or `equipment`. Only equipment needs `--category`, one exact tag from
  `counts.equipment`. Each item has a string `id`, nullable `name` and nullable
  `match` rank. Keep the entire ID, including any qualifiers. Karts include
  `kartItemIds` for model disambiguation. Equipment includes `category`.
  Search sorts by match quality, with stable ID ordering within ties.
  Start at offset zero. Pass `nextOffset` as `--offset` until null.
  The default page size is 20 and maximum is 100.
- `export` requires at least one explicit `--kind`. Repeat for distinct kinds.
  `openkart.catalog-export/1` contains ordered `groups` of `kind` and `items`.
  The total default and maximum are 4,096 items or 8 MiB of encoded JSON
  including the newline, whichever comes first. A single oversized item
  fails with `item_too_large`. Pass non-null `nextCursor` as `--cursor` with
  the same region, kinds in order, category, search and limit. Stop on null.
  On `stale_cursor` (exit 5), discard the partial cache and restart.
- Every response carries the effective region, `warnings` and a revision
  covering the visible catalog, region and engine contract. Check it before
  joining pages. It does not identify every byte of a pack or tuning table.
  Duplicate IDs within one equipment table are omitted from catalog counts,
  lists and exports with an `ambiguous_items_omitted` warning. The old
  `list --json` array and its error behavior are unchanged.
- `tuning` checks the model and row. `openkart.catalog-tuning/1` returns the
  requested `kartItemId`, the registered `effectiveKartItemId`, model, grade
  and one section in `data`. Choose `tunes`, `parts`, `skills`, `exceed` or
  `appearance`.
- `compile` reads an `openkart.tune-compile/1` JSON object with the inline
  `profile` from a read, string `kartId`, integer `kartItemId` and nonempty
  `changes`. Supply concrete `tunes` (objects with `id` and `tier`), `parts`
  (slot to ID), `level`, `research`, `skills` (objects with `id` and `points`),
  or `exceed` set to `stock`. Use `resetPerformance: true` alone to reset.
  Inspect `schema --command api.tune.compile` for types. The result is an
  ordinary profile patch binding the chosen model and row. Compilation
  validates the garage without writing. Submit it with `api profile patch`
  and the source profile revision. Full race validation is separate.

For player changes see [direct profile edits](../tutorial/player-profiles.md#direct-profile-edits).

## Offline machine protocol

```sh
openkart schema --json
openkart schema --command api.profile.read --json
openkart api profile read --profile player.json
```

`schema` returns the `openkart.cli/1` index. Each entry has a dotted
`path` and a `protocol`. Use a path with `--command` to inspect its flags.
Only entries marked `openkart.cli/1` use the new machine contract. Entries
marked `legacy` describe the player CLI grammar and retain their original
streams, including the list array and tuning object. They may have
additional runtime constraints. Only implemented leaf commands appear.

Machine commands always run with JSON and without prompts. The
`--json` and `--non-interactive` switches are optional. Use plain `--help`
for human help or add `--json` for discovery. Only `api config` accepts
`--config`, after the action. These file commands never consult an implicit
config, saved choices, capture settings, a local pack or personal records.

### File documents

- `config read` returns `openkart.config-read/1` with the explicit YAML
  settings in `config` and a `revision`. References remain literal. Missing
  files fail. No settings are merged in.
- `config create` accepts a [settings mapping](../tutorial/configuration.md#complete-config-schema)
  in YAML or JSON. Supply one nonempty path (`client` or `content`) and a `region`, including
  `auto` if desired. Other sections are optional. The file contains only the
  supplied settings. Referenced paths are never opened.
- `config set-profile` validates the selected profile and writes an absolute
  reference. `--clear` removes the reference without following it. Other YAML
  bytes, comments and line endings survive. Edit complex YAML manually if
  the top-level key cannot be changed safely.
- `profile read` returns `openkart.profile-read/1` with a typed `profile` and
  a `revision`. `profile create` accepts the existing JSON file format.
  A partial profile needs only `{"format":"openkart.profile/1"}`.
- `profile patch` is the sole API for editing an existing profile. Supply a
  JSON object such as `{"schema":"openkart.profile-patch/1","set":{"kart":"EXAMPLE"},"unset":["riderColor"]}`.
  Both collections are required and at least one must contain an operation.
  Use canonical top-level fields or `equipment.FIELD`. A value replaces the
  complete field. Use the exact JSON types listed by
  `schema --command api.profile.patch --json`. Null assignments, unknown,
  repeated or overlapping paths, aliases and format changes fail.
  When changing a selector with a pinned counterpart, explicitly set or
  unset the other field too. Resolve lamp, coating and stock Exceed conflicts
  in the same patch. Use `run --dry-run` separately for pack compatibility.

### Commit protocol

Input files may be relative to the working directory. Use `--input -` for
one document on non-terminal stdin and close the stream. Each file and
input document is limited to 1 MiB. Use absolute write targets in an existing,
caller-controlled directory. Use separate regular files. Devices, symlink
redirects and hard links between an input and its output are rejected.
Creation never replaces an existing file.

All file writes return `openkart.file-change/1`. Check `target`, the original
byte `revision` (null for creation), the planned `resultRevision` and
`changes` with `path`, `before` and `after`. An empty path denotes the whole
new document. Null denotes absence in a field change. `validation` is
`offline`. A dry run takes no lock and writes nothing. It cannot test write
permissions. `changed` reports a difference and `committed` records an actual
write. Repeating an equivalent change preserves the original bytes and
timestamp.

For updates, pass the preview's `revision` as `--if-revision`. Any byte
change, even whitespace, can invalidate it. A stale revision fails before
the no-op check. Cooperating updates lock the file, verify its identity and
original bytes, then atomically replace it. Locks are released on process exit.
A busy file reports `busy`. A changed file reports `stale_revision`. External editors can bypass the lock. On conflict
or lost output, reread and review before trying again.

On success, read one JSON value from stdout. On failure, stdout is empty
and stderr contains one `openkart.error/1` object, including on parser
errors. Branch on `exitCode` and `code`. The other fields are `command`
(an array), `field` (nullable), `message`, `committed` and `retryable`.
The index lists these categories in exit-code order.

| Exit | Meaning | Typical code |
| --- | --- | --- |
| 0 | Success | No error |
| 1 | Internal failure | `internal_error` |
| 2 | Invalid arguments | `usage` |
| 3 | Missing path or interactive stdin | `not_found`, `interaction_required` |
| 4 | Invalid document or unsafe YAML edit | `invalid_document`, `unsupported_layout`, `invalid_replay` |
| 5 | Write conflict or unsafe target | `already_exists`, `busy`, `stale_revision`, `stale_plan`, `unsafe_target` |
| 6 | I/O failure | `io_error` |

## Configuration transactions

Use `schema --protocol openkart.config-patch/1` to inspect the editable paths.
A patch contains up to 256 distinct replacements and deletions. Keys belong
to `defaults`, `video`, `audio`, `controls.active` or
`controls.profiles.NAME.ACTION`. Use a complete string or key array per
action. Names accept letters, numbers, hyphens and underscores. Deleting a
leaf restores inheritance and removes empty parents.

```json
{"schema":"openkart.config-patch/1","set":{"video.width":1200,"controls.active":"custom","controls.profiles.custom.accelerate":["W","Up"]},"unset":["defaults.track"]}
```

```sh
openkart config set --config "$CFG" --set video.width=1200 --unset defaults.track --dry-run --json
openkart api config patch --config "$CFG" --input "$PATCH" --dry-run
openkart api config patch --config "$CFG" --input "$PATCH" --if-revision "$REV"
```

Use the original revision from the preview of the **same** input. Use plain
block mappings, single-line scalars and arrays or the key lists emitted by
`config init`. Duplicate keys, anchors, merges, multiple documents and
ambiguous window/video layouts fail with a line number. The CLI verifies
the entire reconstructed mapping before committing any change.

## Exact races and sharing

Start with exact catalog IDs and an explicit region. A minimal spec is
`{"schema":"openkart.race-spec/1","trackId":"TRACK","kartId":"KART","characterId":"DRIVER"}`.
Include `kartItemId` for ambiguous models. Optional fields include an inline
`profile`, `laps`, `speed`, `mode`, `era` and `ghost` (off). The plan validates
pack selections. Device startup is deferred to execution. Neither API races
nor strict plan runs use the implicit config, saved choices or PB storage.

```sh
openkart api race plan --client "$PACK" --region "$REGION" --input "$SPEC" > "$PLAN"
openkart api race simulate --client "$PACK" --input "$PLAN" --ticks 300
openkart api race capture --client "$PACK" --input "$PLAN" --screenshot "$NEW_PNG"
openkart api share encode --input "$PLAN" | openkart api share decode --input -
```

Keep the entire `openkart.race-plan/1` document. Consumers recompute the
selection and revisions and reject drift with exit 5. A revision provides
no authority to open files. Strict desktop runs require `--plan` and exactly
one binding, `--client` or `--content`. For both bindings `catalogRevision`
matches `api catalog pack` for the same region. It covers catalog rows and
capabilities, independent of the chosen race. `selectionRevision` binds
resolved options, compiled course and vehicle inputs and any selected
package pins. Regenerate old plans or plans with either revision changed.
Presentation media is loaded only when needed for display. Results distinguish host calls from episode advances. A capture
needs a desktop GPU and one new absolute target in an existing directory.
Its outcome is `captured`. All three consumers return `openkart.race-result/1`.

Share encoding selects portable fields only. Decode accepts the JSON token
envelope or a bare token. The encoded race requires the versioned share envelope and an explicit era.
Existing `openkart.share/1` tokens use named JSON objects for parts, progression
and individual skills. All share readers reject positional arrays in those
fields. The `skills` list itself remains an array.
Revalidate the resulting spec locally. Tokens are readable by anyone and
omit local bindings, records and scripts. Player commands use `share make`
and `share decode TOKEN`.

## Offline KSV

Inspect lists zero-based riders and stamp counts. Duration uses the last
stamp and playback offset. Sample accepts milliseconds from zero through
the selected rider's duration. The response distinguishes recorded status,
derived pose and unavailable input or telemetry. No personal text is returned.
Limits are 8 MiB on disk, 4 MiB decoded, eight riders and 65,536 total samples.

## Player command migration

Use `run --dry-run --profile FILE` for preflight and `share decode TOKEN`
for a portable spec. Use `profile edit --profile FILE` with explicit
`--set PATH=JSON` and `--unset PATH`. Use `--reset-performance` alone for a reset.
Both init commands protect existing files. Use `profile use` to switch profiles, or specify a new config path for a fresh configuration.

## Global options and config lookup

| Option | Meaning |
| --- | --- |
| `--config <PATH>` | Use this YAML config file instead of the default. |
| `-h`, `--help` | Print help and exit `0`. |
| `-V`, `--version` | Print version and exit `0`. |

The active config path is resolved in this order:

1. `--config <PATH>`
2. `OPENKART_CONFIG` environment variable (when non-empty)
3. `~/.openkart/config.yaml` (or `%USERPROFILE%\.openkart\config.yaml` on Windows)

Config values are resolved as **CLI flags > config file > built-in defaults**.
Relative `client` paths in the YAML file are resolved against the directory
containing the config file. See the
[configuration guide](../tutorial/configuration.md) for every YAML key and
default.

## `openkart run`

Runs a race from the local pack. `openkart [OPTIONS]` without a subcommand is
the same as `openkart run [OPTIONS]` for live races.

Use `openkart run --dry-run` with the **complete** intended arguments, including
`--local-player` or `--headless --ticks N` when applicable. Inspect the JSON
`race` and `execution` fields. Only remove `--dry-run` to start the same setup.
For desktop previews, `execution.desktop` reports the resolved width, height,
fullscreen and vsync settings and the active controls profile. For headless
runs the field is null. Repeat piped inputs. The command validates CPU initialization and local driver
admission without advancing ticks, creating a window or exporting a recording.
It cannot verify GPU rendering, keyboard input or output file permissions.
`desktopVerified` is false. `officialPb` reports rule eligibility, whereas
`records: "off"` describes the preview only. Set `--records off` explicitly
for live runs that should avoid personal records, or use `--one-shot`.
Use `share make` separately for a token.

For regular infinite boost on modern packs, use `--speed standard --mode infinite-boost`.
This keeps the standard boost duration. Reserve `--speed infinite` for extra-long boosts.

```sh
openkart run --track YOUR_TRACK --kart YOUR_KART --character YOUR_CHARACTER
openkart --speed standard --mode infinite-boost --controls wasd
openkart run --headless --ticks 300 --track YOUR_TRACK
```

| Option | Value | Default / fallback | Meaning |
| --- | --- | --- | --- |
| `--region <REGION>` | Pack resource locale | Config `region`, then `auto` | Selects localized HUD assets, countdown, and display names. Classic speed grades use `kr-retro` for Korean locale and `cn-retro` otherwise. Modern grades use `cn`. |
| `--client <PATH>` | Local `Data` directory | Config `client` | Directory containing `aaa.pk` and its archives. Reads in place, read-only. |
| `--one-shot` | flag | off | Requires `--client` or `--content`. Skips YAML, the default profile, saved choices, ghosts and PBs. Explicit `--profile` and live `--record` are allowed. Screenshots are excluded. |
| `--track <ID_OR_NAME>` | Asset ID (case-insensitive), localized display name or keyword | Config `defaults.track`, else first local track | Track selector. |
| `--kart <ID_OR_NAME>` | Asset ID, localized display name or keyword | Config `defaults.kart`, else first local kart | Kart selector. |
| `--character <ID_OR_NAME>` | Asset ID, localized display name or keyword | Config `defaults.character`, else first local character | Character selector. |
| `--speed <GRADE>` | `auto`, `standard`, `s0`, `s1`, `s2`, `s3`, `s4`, `s5`, `infinite`, `s8`, `rookie`, `beginner`, `l3`, `l2`, `l1`, `pro` (case-insensitive) | Config `defaults.speed`, else `standard` for modern packs or `l1` for classic packs | Speed grade. Modern packs expose `standard`, `s0`–`s5`, `infinite`, `s8` (`cn` channel); classic packs expose `rookie`, `beginner`, `l3`, `l2`, `l1`, `pro` (region-aware: `kr-retro` for Korean packs, `cn-retro` otherwise; P872 selectors `beginner`, `l3`, `l2`, `l1` can use a local stock table). |
| `--mode <MODE>` | `time-attack`, `infinite-boost` (case-insensitive; `speed-solo`, `speed-team`, `item-solo`, `item-team`, RP, and item/bokbulbok modes are currently rejected as unimplemented) | Config `defaults.mode`, else `time-attack` | Race mode. |
| `--dry-run` | flag | off | Preview a race without starting it. Explicit `run` only. Excludes story, direct rooms, screenshots and strict plans. |
| `--local-player` | flag | off | Add a second local keyboard driver in a desktop time trial with a free grid slot. Use the [numeric keypad controls](../README.md). Each half of the screen follows its driver. Local karts collide. Solo records and best ghosts are read-only. |
| `--connect HOST:PORT` | numeric IP and port | off | Drive or spectate in the native window. Requires an exact `--track`, a writable invitation and a server fingerprint. |
| `--invite FILE` | private invitation | none | Use the seat in this file. Successful connections update the file for reconnects. |
| `--pin HEX` | certificate fingerprint | none | Verify this value with the host over a trusted channel. |
| `--rules FILE` | room rules | default room | Supply the same rules as the host, including optional teams, contact and items. |
| `--ghost <VALUE>` | `off`, `best`, or a KSV path | Config `defaults.ghost`, else `off` | Selects playback. `off` still permits eligible local PB reads and writes. `best` requires local access. An explicit KSV challenge reads only the supplied replay and never saves a PB. |
| `--record FILE` | New KSV | off | Preview and launch reject an existing target. Save the first completed live episode independently of PB eligibility. See [recording](viewers.md#recording). |
| `--records` | `local` or `off` | Offline desktop runs and observer sessions use `local`. Control, headless and screenshot use `off`. Direct rooms always disable local records. | `off` skips all local PB access and rejects `--ghost best`. Scripts and captures can explicitly opt into read-only `local` access. |
| `--records-dir <DIR>` | Directory | `OPENKART_GHOST_DIR`, then the user ghost directory | Explicit storage root. Does not enable records by itself. |
| `--controls <PROFILE>` | Named profile from `controls.profiles` | Config `controls.active`, else `default` | Select a control profile for this run. |
| `--rider-color <ID>` | Non-negative integer color ID | profile `riderColor` | Override the rider's palette color for this run. Unlike `colorId`, this does not recolor the kart. |
| `--laps <N>` | Integer `>= 1` | Read from the track asset (fallback `3`) | One-off lap-count override. Never stored in YAML. |
| `--width <N>` | Integer `1`–`4096` | Config `video.width`, else `1280` | Desktop window width in logical pixels. |
| `--height <N>` | Integer `1`–`4096` | Config `video.height`, else `720` | Desktop window height in logical pixels. |
| `--fullscreen` / `--windowed` | flag | Config `video.fullscreen`, else windowed | Select fullscreen or windowed desktop mode for this run; the flags conflict with each other. |
| `--vsync <MODE>` | `on`, `off` | `on` | Set vertical sync for this desktop window only. Available with regular `run`, its shorthand, desktop `session` and `replay play`. |
| `--legacy-stock <PATH>` | Authorized local stock JSON | none | Supplies exact stock overrides for compatible legacy packs at `beginner`, `l3`, `l2`, and `l1`. See the [input format](p872-stock.md). |
| `--profile <PATH>` | [Player profile](../tutorial/player-profiles.md) JSON | YAML `profile` | Select a file for this run. With a profile active, kart and character must resolve after merging. |
| `--no-profile` | flag | off | Skip the configured profile. |
| `--no-loadout-defaults` | flag | off | Skip both YAML loadout layers. |
| `--share <TOKEN>` | URL-safe Base64 JSON | none | Replay shared settings using your own client. Replaces the profile and ignores YAML loadouts. |
| `--race-equipment` | File or `-` for piped JSON (1 MiB) | none | Supply a bare [equipment object](race-equipment.md). Use named fields for stdin and one-shot files. Avoid repeating fields supplied by shortcuts. |
| `--kart-item-id <ID>` | Catalog row number | Equipment `kartItemId` | Selects the vehicle row for this race. Requires a kart equipment catalog. Parts, level and flying pet shortcuts infer a missing row only when the model has one match. Choose an explicit row if multiple IDs are listed. |
| `--parts <VALUE>` | `top` or a list such as `engine=30,wheel=30` | none | Replace the entire Xun parts set using local catalog values. |
| `--level <VALUE>` | Integer or `max` | none | Set Xun level while preserving research and skill allocations. |
| `--flying-pet <ID>` | Flying pet item ID | none | Look up the ID with `api catalog list --kind equipment --category flyingPet` and the same client and region. |
| `--skid-mark <ID_OR_NAME>` | Item ID, localized name or keyword | none | Select a drift mark cosmetic. |
| `--exhaust <ID_OR_NAME>` | Item ID, localized name or keyword | none | Select a boost exhaust cosmetic. |
| `--tail-light <ID_OR_NAME>` | Item ID, localized name or keyword | none | Select a tail-light cosmetic. |
| `--wrap <ID_OR_NAME>` | Item ID, localized name or keyword | none | Select a vehicle wrap cosmetic. |
| `--bypass-param-confirm` | flag | off | Skip the final confirmation for matched parameters. Ambiguous keywords still require a choice or a saved match. |
| `--headless` | flag | off | Run the fixed-tick simulation with scripted full throttle and no window or GPU. |
| `--ticks <N>` | Integer `>= 1` | `300` | Maximum headless ticks, including countdown. Requires `--headless`; passing it without `--headless` is an error. |
| `--screenshot <PATH>` | PNG output path | none | Save one race frame to a new file in an existing directory. No capture scripts, sibling images or overwrites. Only for desktop `run` and its shorthand. |
| `--era <ERA>` | `auto`, `peak`, `origin`, `classic`, `wide-pack`, `wide`, `dual`, `modern` | Shared selection, else `auto` | Advanced override for [cross-era comparisons](driving-eras.md#advanced-comparisons). Available after `run` or `session`, or without a subcommand. |

See [defaults by speed](driving-eras.md#defaults-by-speed) and
[record and share compatibility](driving-eras.md#records-and-sharing).

`--local-player` requires `time-attack`. Replays reserve their starting slots and remain non-colliding. Explicit `--record` exports are separate from solo bests.
It cannot be combined with `--headless`, `--story`, `--plan`, `--share` or `--connect`.

Use [direct race setup](../crates/direct/README.md) for the server and invitation commands.
`--invite`, `--pin` and `--rules` require `--connect`. Use a matching server build.
For client data, the room fixes the region, speed, laps and rules. Set `rider` for a shared
loadout or `riders` for one kart, character and equipment selection per driving
seat in invitation order. Every participant needs the same rules file.
Omit local overrides, including `--era`, `--mode`, `--profile`, `--ghost`,
`--record`, `--records` and `--records-dir`. Direct play also rejects
`--local-player`, `--story`, `--plan`, `--share`, `--headless` and `--screenshot`.
The race continues while a window is unfocused. Spectators follow the first car.

`--vsync on` keeps FIFO presentation. With `--vsync off`, OpenKart requests
Immediate, which may tear. If unavailable, it uses Mailbox (newest frame at
refresh), then FIFO (vertical sync remains on). The selected mode is reported
on stderr when requesting `off`, including after device recovery. The OS or
driver may still synchronize presentation. This launch option leaves simulation
timing and frame limits unchanged. It does not apply to headless runs, hosted
sessions or strict race plans and is never stored in config or share tokens.

Video settings are configured under `video` in YAML. `z7_head_effect` defaults
to `true`; set it to `false` to hide the Z7 vehicle head effect. The setting is
read by desktop rendering and does not affect headless runs. Set
`stress_mirror` to `false` to disable the rear-view mirror and its extra world
pass. It defaults to `true`. Item cut-ins stay enabled. `display_filter`
accepts `off`, `crt`, or `crt-heavy` and defaults to `off`. The desktop draws a
final vignette mask with four-pixel scanlines and three-pixel RGB stripes;
`crt-heavy` uses a stronger mask. A color remap, channel offset, glow, and the
internal `pixel` presentation mode are not exposed by the native config.

Behaviour notes:

- If a selector is omitted and absent from the config file, OpenKart uses the
  first available asset of that kind in the local pack. If the pack has no
  assets of that kind, it exits with an error.
- Selectors are matched against asset IDs case-insensitively, then against
  localized display names case-insensitively. Explicit asset and cosmetic
  flags also accept ordered keywords as in `openkart list tracks --search QUERY`.
  See [keyword selection](../tutorial/getting-started.md#keyword-selection)
  for confirmation, saved choices and non-interactive use.
- P872 stock speeds use the client's `BodyParam` and shared speed baseline when
  there is no matching local stock row. The CLI warns, reports
  `physics_source: "p872_client_baseline"`, and disables ghost and best record
  access for that race. A matching local row reports
  `physics_source: "p872_local_stock"`.
- Headless mode applies full throttle after the countdown and advances the
  deterministic simulation clock by 16 ms per driving tick. It exits with
  `finished` when the route finishes or `tick_limit` when the tick budget is
  exhausted.
- A desktop run opens a native window (`video.width` × `video.height` from the
  config, default `1280` × `720`) and drives the simulation with a wall-clock
  accumulator in 2 ms fixed physics substeps (capped at 100 ms per frame while
  retaining catch-up backlog). While assets load, a centered status card shows
  the current step and elapsed wait time. During driving, `Escape` pauses and
  opens the authored menu; use its close control or `Escape` to resume, retry to
  restart, or leave to exit. Escape is ignored during countdown. At the results
  screen, wait for the finish animation and result music to complete. Press
  `C` to copy a shared launch command, `Enter` or `Space` to race again with the same setup, or `Escape` to exit.
  `--screenshot` exits after the captured frame. If the window stays hidden
  or stops redrawing, the desktop fails the capture after 15 seconds of waiting.
  This limit applies to the wait for a frame after loading, including a new
  wait after mounting the scene. It does not interrupt loading or GPU calls.
- Desktop runs load the track's authored BGM and race cues from the local pack
  and play them through the system default output device according to the
  `audio.*` settings; `--headless` and `--screenshot` never open an audio
  device. During a desktop race, F6 toggles road audio, F7 toggles effects,
  and F8 toggles music. F1/F2 lower/raise effects volume and F3/F9 lower/raise
  music volume in ten-percentage-point steps. F11 restores the audio defaults.
  Assigned driving keys take priority. Changes apply immediately for the
  current run.
- Unimplemented native runtime features are rejected explicitly with actionable
  errors rather than silently ignored: team/item/speed-solo/RP/bokbulbok race
  modes. `video.antialiasing` supports `off`, `fxaa`, and `smaa`; `--ghost best`
  enables local best ghost playback. An explicit `.ksv` path starts a
  playback challenge and reports missing or corrupt files with their path.
- The local best uses the readable PB when one of its JSON or KSV files is
  damaged. The desktop window title and stderr report the issue. Finishing an
  eligible race recovers the damaged active record; the damaged bytes are
  preserved beside the original file with a `.corrupt-N` suffix. Performance
  equipment and flying pets allow PB and ghost saves. P872 client-baseline races, explicit ghost
  challenges, and external courses disable record saving. The final summary
  includes `best_ms`, `new_record`, and any `record_notice`. Inspect
  `race_metadata.equipment` and `race_metadata.performanceModified` for this
  run. `best_metadata` describes the best result, which may be from a different run.
- Desktop control profiles, speed grades, supported modes, video settings, and
  YAML templates are documented in
  [tutorial/configuration.md](../tutorial/configuration.md).

## `openkart list`

```sh
openkart list tracks     [--client <PATH> | --content <PATH>] [--region <REGION>] [--search <QUERY>] [--json]
openkart list karts      [--client <PATH> | --content <PATH>] [--region <REGION>] [--search <QUERY>] [--json]
openkart list characters [--client <PATH> | --content <PATH>] [--region <REGION>] [--search <QUERY>] [--json]
openkart list equipment --category <CATEGORY> [--client <PATH>] [--region <REGION>] [--search <QUERY>] [--json]
```

Lists assets discovered in the selected catalog. With an explicit directory
and region, the command skips ambient YAML. An explicit `--config` is still
read and validated. Static v1 collections have no equipment catalog.

| Option | Meaning |
| --- | --- |
| `--client <PATH>` | Local `Data` directory. Falls back to config `client`. |
| `--content <PATH>` | Static content directory. Falls back to config `content`. |
| `--region <REGION>` | Locale for display names. Falls back to config `region`, then `auto`. |
| `--search <QUERY>` | Search IDs and localized names in character order. Exact IDs rank first, then full names, compact matches, substrings and skipped characters. |
| `--json` | Print a machine-readable JSON array instead of aligned text rows. |

Human output prints one asset per line. When a localized display name exists it
is printed after the ID, aligned to the widest ID in the result; otherwise the
row contains the ID only. Results are sorted by ID.

`equipment` accepts these case-insensitive ItemTable tags or category names:
`character`, `color`, `kart`, `plate`, `goggle`, `balloon`, `headBand`,
`headPhone`, `handGearL`, `uniform`, `decal`, `pet`, `aura`, `specialKit`,
`ridColor`, `rpLucciBonus`, `flyingPet`, `skidMark`, `partsBoosterEffect12`,
`partsTailLamp`, `partsTailLamp12`, `partsCoating`, `partsCoating12`,
`partsEngine`, `partsHandle`, `partsWheel`, `partsBooster`, `partsEngine12`,
`partsHandle12`, `partsWheel12`, `partsBooster12`, `tuneEnginePatch`,
`tuneHandle`, `tuneWheel`, `tuneSupportKit`, `skid mark`, `exhaust`,
`tail light`, or `wrap`. Matching is case-insensitive. Categories shared by
generations qualify an ID with its ItemTable tag in the result.

With `--json`, stdout is a single-line JSON array of objects:

```json
[{"id":"your_asset_id","name":"Localized display name"}]
```

| Field | Type | Meaning |
| --- | --- | --- |
| `id` | string | Canonical asset ID discovered in the local pack. |
| `name` | string or `null` | Localized display name from the pack's own tables, or `null` when unavailable. |

Region values are case-insensitive. `auto` detects the locale from the pack.
For `cn`, `kr`, `tw`, `en`, and `zz`, OpenKart checks the selected locale
first, followed by shared (`@zz`) and unlocalized files.

## `openkart config`

| Command | Behavior |
| --- | --- |
| `openkart config init --client <PATH> [--track <ID>] [--kart <ID>] [--character <ID>]` | Writes the active config file, creating parent directories. Stores the client path as an absolute path. Refuses to overwrite existing files. |
| `openkart config show` | Prints the active config path and all resolved values (config values merged with built-in defaults) as YAML. Also works when the file does not exist yet. |
| `openkart config path` | Prints the active config file path and nothing else. |

`config init` options:

| Option | Required | Meaning |
| --- | --- | --- |
| `--client <PATH>` | yes | Local `Data` directory. Must not be empty. Relative paths are stored as absolute paths. |
| `--region <REGION>` | no | Write the top-level `region` setting. Defaults to `auto`. |
| `--track <ID>` | no | Default track selector; when omitted, runs fall back to the first local track. |
| `--kart <ID>` | no | Default kart selector; when omitted, runs fall back to the first local kart. |
| `--character <ID>` | no | Default character selector; when omitted, runs fall back to the first local character. |
| `--speed <GRADE>` | no | Default speed grade. Accepts the run grades or `auto`; when omitted, runs select `standard` for modern packs and `l1` for classic packs. |
| `--mode <MODE>` | no | Default supported mode: `time-attack` or `infinite-boost`. |
| `--ghost <VALUE>` | no | Default ghost policy: `off`, `best`, or a `.ksv` file path. Relative YAML paths use the config file's directory. |
| `--profile <PATH>` | no | Default player profile path. |
| `--controls <PROFILE>` | no | Default active control profile. |
| `--width <N>` / `--height <N>` | no | Window dimensions, each from `1` to `4096`; defaults are `1280` × `720`. |
| `--fullscreen` | no | Start in fullscreen mode; omitted means windowed. |
| `--antialiasing <MODE>` | no | `off`, `fxaa`, or `smaa`; default `off`. |
| `--config <PATH>` | no (global) | Write to a specific config path instead of the default. |

All other persistent settings (`speed`, `mode`, `ghost`, `video`, `audio`,
`controls`) are edited directly in the YAML file; see the
[configuration guide](../tutorial/configuration.md). In the current native
runtime, BGM and effects default to enabled, road-surface audio defaults to
off, and both volume values default to `1.0` (`bgm_enabled: true`,
`fx_enabled: true`, `road_sound: false`, `bgm_volume: 1.0`, `fx_volume: 1.0`);
volumes must be finite numbers in `0.0`–`1.0` or the config is rejected,
`video.antialiasing` supports `off`, `fxaa`, and `smaa`, `defaults.mode`
supports `time-attack` and `infinite-boost`, and `defaults.ghost` supports
`off`, `best`, and `.ksv` paths. Laps are not a YAML setting and can only be
overridden per run with `--laps`.

## Player command exit codes

| Code | Meaning |
| --- | --- |
| `0` | Success: race completed or reached its headless tick limit, list/config command succeeded, or `--help` / `--version` was printed. |
| `1` | Runtime, configuration, pack, or selection error. Examples: missing client, unreadable `aaa.pk`, malformed YAML, invalid YAML value, unknown profile/asset selector, missing asset files, missing or corrupt ghost file, or passing `--ticks` without `--headless`. The error is printed to stderr with an `openkart: ` prefix. |
| `2` | Command-line usage error reported by argument parsing: unknown subcommand or flag, missing option value, invalid enum value or numeric range (for example `--laps 0` or `--ticks 0`), or conflicting flags (for example `--headless` with `--screenshot`). Diagnostics go to stderr. |

Successful command output goes to stdout. Errors and diagnostics go to stderr,
so scripts can capture stdout without mixing in log lines.

## Headless JSON output schema

With `--headless`, the last line on stdout is one compact JSON object. The same
summary shape is printed by the desktop runner when the window exits.

```json
{"outcome":"tick_limit","track":"YOUR_TRACK","kart":"YOUR_KART","character":"YOUR_CHARACTER","laps":3,"completed_laps":0,"section":0,"ticks":300,"elapsed_ms":1808,"position":[0.0,0.0,0.0],"velocity":[0.0,0.0,0.0],"distance":0.0}
```

| Field | Type | Meaning |
| --- | --- | --- |
| `outcome` | string enum | `finished` when the route finishes, `tick_limit` when the headless tick budget is reached, or `quit` when a desktop session is closed by the user. Headless runs emit `finished` or `tick_limit`. |
| `ranks` | optional array | Official places in grid order when settled standings are available. A `null` entry marks a DNF. |
| `team_scores` | optional array | Settled team standings in winning order. Each entry has `team_id`, `points` and `best_rank`. |
| `track` | string | Resolved track asset ID. |
| `kart` | string | Resolved kart asset ID. |
| `character` | string | Resolved character asset ID. |
| `era` | string | Effective policy after resolving `auto` by speed. The `peak` policy still selects handling per kart. |
| `laps` | integer | Effective lap count for the run (track value, or `--laps` override). |
| `completed_laps` | integer | Completed laps, capped at `laps`. |
| `section` | integer | Current route section index. |
| `ticks` | integer | Headless host calls including countdown. Desktop counts clock advances in the final episode. Both retry paths reset the desktop count. |
| `elapsed_ms` | integer | Driving time in milliseconds, excluding countdown (driving ticks × `16` in headless mode; accumulated 2 ms substep time in desktop mode). |
| `best_ms` | integer or null | Local PB time in milliseconds, or the target time of an explicit ghost challenge. |
| `new_record` | boolean | Whether this run successfully saved a faster local PB. |
| `record_notice` | optional string | Record eligibility, file recovery, or save diagnostics when present. |
| `position` | array of 3 numbers | World-space `[x, y, z]` kart position. |
| `velocity` | array of 3 numbers | World-space `[x, y, z]` velocity. |
| `distance` | number | Continuous course distance along the route. |

Example: a 300-tick headless run on a track whose countdown is 187 ticks
processes `113` driving ticks, so `elapsed_ms` is `1808` (`113 × 16`), while
`ticks` remains `300`. Consumers should parse stdout as JSON and ignore unknown
additional keys for forward compatibility.

## Examples

```sh
# Configure once
openkart config init --client /path/to/Data

# Inspect the pack live
openkart list tracks --json
openkart list karts --search YOUR_QUERY

# Run with defaults from the config file
openkart run

# Override selectors and options for one run
openkart run \
  --track YOUR_TRACK --kart YOUR_KART --character YOUR_CHARACTER \
  --speed standard --mode time-attack --ghost off --controls wasd --laps 3

# Deterministic headless run for scripts
openkart --config /path/to/config.yaml run \
  --client /path/to/Data --track YOUR_TRACK --kart YOUR_KART \
  --character YOUR_CHARACTER --headless --ticks 300

# Capture the first native GPU frame and exit
openkart run --track YOUR_TRACK --kart YOUR_KART --character YOUR_CHARACTER \
  --screenshot frame.png
```
