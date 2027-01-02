# OpenKart CLI workflows and behavior

Use the [generated command reference](commands.md) for syntax and flags.
For the installed version, run `openkart --version` and
`openkart schema --command run`. Replace `run` with any dotted path from
`openkart schema --json`. See [launcher integration](../integration/public-api.md#launcher-integration)
for pack discovery, static previews and interactive 3D views.

## Terminal menu

Run `openkart play` or `openkart play --client "/path/to/Data"`. With no
arguments the CLI opens this menu only when all three standard streams are
terminals and CI is unset. For scripts, use the explicit commands. The menu
prints each generated command to stderr and flushes it before starting the
process. It passes arguments directly. Copy the printed line in the same
working directory and environment, using a POSIX shell or PowerShell on Windows.
Queries consume the child command's JSON or YAML. Direct commands keep their
normal stdout. Never post terminal logs containing private invitation paths.

- On first use, press Enter after the preflight to use Data once or choose
  **Save and use** to keep the path.
- In an interactive catalog, type a name or ID, move with ↑↓ and press Enter.
  Use Tab to switch filter groups, ←→ to change categories and Ctrl+R to reset.
  Esc clears a search before returning. Delete leaves the list directly.
  Use exact IDs in scripts because menu numbers may change. See the
  [Python example](../integration/public-api.md#from-catalog-lookup-to-a-simulation-in-python).
- Closing a game window returns to the screen that launched it. The lesson
  and story menus refresh progress and retain the current page and search.
  Press `b` in a mission list to return to the same chapter page. Time trials
  retain your choices, and LAN returns to the host/join menu. This navigation
  lasts for the current CLI session. Commands with an explicit course or
  mission ID still run once.
- The main menu has seven entries in order. Choose **Time trial**, **License tests**,
  **Story mode**, **Multiplayer**, **My Room**, **Garage** or **Settings**.
- Press `5` for **My Room**. Edit nickname, kart, character or equipment with
  `1`–`4`. Changes save to the active profile. Press `5` for story and license progress.
- Press `7` for **Settings** to view the game config or change the Data folder.
- In **Time trial**, choose track with `1`, speed with `4` and laps with `5`.
  If a legacy preset is available and no trial choices are cached, press `i` to
  import it. Press `7` to set the ghost (default, off or personal best when
  available). The menu remembers each confirmed selection immediately, even
  if you leave before racing. Driver and kart changes update the active
  profile. Guests keep these choices locally without creating a profile.
  Delete undoes the last edit and updates the remembered choice. Press `0`
  to return to the current profile and default race settings.
  Time trial opens the My Room editors directly. Press `2` for the kart or
  `3` for the driver. Selecting or cancelling returns you to Time trial.
  Press `6` to change equipment. Changes save as you go. Press Esc on the
  equipment list to return directly to the race setup.
  In Multiplayer, press `7` for the kart, `8` for the driver or `9` for equipment.
  Each editor returns directly to Multiplayer. In My Room and Multiplayer,
  highlight the kart to see its modifications in the footer. The equipment
  row shows how many slots are in use. Press Esc or `b` to go back.
  Paint and skid marks follow the rider across kart changes and garage resets. Story missions with a fixed kart or driver keep their required choices.
  The menu caches track, speed, laps and ghost mode under `~/.openkart/cache/`,
  scoped by config path and pack. Direct runs ignore these menu preferences.
  Opening an old profile in the menu migrates `freeRace` and story resume
  positions to the local cache. Clearing that cache leaves account progress,
  vehicle builds and settings intact.
- Press `6` on the main menu to open **Garage**. The picker focuses the profile kart.
  In **Time trial**, the kart list marks modified karts and shows the selected kart's
  upgrades. Press Enter to switch immediately or Ctrl+G to edit the highlighted
  kart and return to the same search and filters. The engine filter lists available
  generations from newest to oldest (迅, V1, X, 9, New, HT, Z7, SR, PRO, R4, G3, E2, C1).
  Mode, series and engine each put unclassified karts in **Other** so each filter covers the whole list.
  In Garage, press Enter on a kart to view its parts, level and appearance.
  On supported Xun karts, press `2` to set the level and `4` to allocate
  performance points to up to three attributes. Level 5 provides 15 points.
  Select an attribute again to reduce or refund its points. The menu asks
  before unlocking required research. Each edit saves to the garage immediately. Delete in Time trial leaves garage changes intact.
  Switching karts restores the selected model's saved upgrades and appearance.
  Unmodified models start at stock. The default profile uses an optional
  `garage.json` beside `config.player.json`. Custom profile filenames append
  `.garage.json`. Back up both files to retain parked vehicles. Only modified
  models have garage entries. Returning to stock removes the entry.
- Select **Check setup** to show the resolved settings from `run --dry-run`. Current choices
  show explicit overrides and indicate which values use defaults. Select **Start race** and press Enter to start a desktop
  race with `run --remember`. After the window exits normally it saves the
  resolved track, kart, character, speed and laps per player and pack for replay.
  This history leaves the profile defaults unchanged.
  Press lowercase `l` at the main menu to review those choices before launching.
  This starts a new race and applies the current profile and settings.
- `openkart progress` shows recorded courses, completed missions and the last
  mission. Use `--json`, `--story-only --json` or `--last-race --json` for
  structured reads. `openkart lesson --json` lists course availability.
  Press `r` to restart the last saved story mission from its beginning.
  If the story file cannot be read, back it up. Run the suggested
  `run --story play --records off` command to play without reading or updating history.
- For LAN play, see [hosting and joining](../../crates/direct/README.md).
  Press 1 for a quick speed race or 2 for a quick item race. Share the guest
  code privately. Press 3 to paste a room code, 4 to repeat the last action,
  5 for a custom server with one code per driver, or 6 for a manual file and PIN.
  Each race gets new codes. Hosts get a new directory each time.
  When replaying a printed single-room command,
  omit the last directory argument or choose an unused path.
  The terminal does not save invitations or fingerprints in the race selection.

## Find the right entry point

| Goal | Start here | What to check |
| --- | --- | --- |
| Drive for the first time | [Getting started](../../tutorial/getting-started.md) | The pack opens and the chosen course is available |
| Check or launch one race | [Run](#openkart-run) | Match the resolved race and execution options to the request |
| Find a name or ID | [Player lists](#openkart-list) | Keep the full ID, including any prefix |
| Export a catalog or inspect tuning | [Catalog and garage](#local-catalog-and-garage) | Keep the region and revision fixed across pages |
| Save a setup | [Configuration](../../tutorial/configuration.md) or [player profiles](../../tutorial/player-profiles.md) | Choose the file that owns the change |
| Automate file edits | [Commit protocol](#commit-protocol) | Distinguish a proposed change from a committed write |
| Reproduce a race or use a token | [Plans and sharing](#exact-races-and-sharing) | Validate the selection against the local pack |
| Inspect or watch a replay | [Offline KSV](#offline-ksv) and [viewers](../integration/viewers.md) | Check the duration and rider count |
| Interpret results | [Exit codes](#player-command-exit-codes) and [race summary](#headless-json-output-schema) | A successful process can stop at the tick limit |
| Set up an agent | [Agent skill](#agent-skill) | Check which installed copy the agent loads |

## Synopsis

Use `openkart run` for interactive selection or an isolated one-off race.
Use `openkart api` for explicit JSON requests. The [machine protocol](#offline-machine-protocol)
defines file inputs, error codes and response shapes. For a launcher that
needs live controls or event streams, use [session](commands.md#openkart-session).

A race session needs an [event pipe](../integration/session.md), a [GPU preview endpoint](../integration/preview.md)
or both. Each output uses its own transport. See [viewers](../integration/viewers.md) for
windowless hosted races, the garage, single PNGs and read-only replay.
Desktop control requires events and defaults records to `off`. External
driving requires control. See [session channels](../integration/session.md#desktop-control-and-input).

Only `run` and its shorthand accept the direct room options `--connect`,
`--invite`, `--pin` and `--rules`. `share make` rejects
`--local-player`, `--headless`, `--ticks`, `--vsync`, `--fps-limit`, `--screenshot`, `--nickname` and `--plan`.
For an isolated race, use `--one-shot` with `run`, `session` or `share make`.
Supply exactly one of `--client DIR` and `--content DIR`. Omit `--config` in every position.

`session` rejects `--screenshot`, `--plan` and the direct room options.
Use `session --local-player` only for a live desktop time trial. Replay,
showroom and hosted sessions cannot use the second keyboard driver.
External input (`--input-v1`) takes over driving and also excludes `--local-player`.

For player commands, `--config <PATH>` is a global option and may appear before or after a
subcommand. With no arguments, `openkart` opens the [terminal menu](#terminal-menu)
in an interactive terminal. If `CI` is set or any standard stream is redirected,
it prints help and exits with the clap usage code. Use `openkart --help` to
request help explicitly.

## Static content v1

On Unix, select a [loose package or an OKRM/OKPK release](../content-v1/README.md)
with `--content DIR` or the YAML key `content`. The player uses the same
configuration, profiles and record policy for both resource providers. Combining `--client` with `--content` is an argument error.

Check an unpacked collection before launching. Replace DIR with its path.

```sh
openkart content validate DIR
openkart list tracks --content DIR --region auto --json
openkart run --dry-run --one-shot --content DIR --headless --ticks 300
```

For a packed collection, start with the list command. To execute the simulated
race, remove only `--dry-run` and inspect [the result](#headless-json-output-schema).

`content validate` checks the complete loose tree and emits a JSON report or
a [machine error](../content-v1/interfaces.md#diagnostics). Use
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

For a [direct room](../content-v1/interfaces.md#direct-rooms-and-recording),
use the authored lap count. Use `--rules FILE` on all peers to select
per-seat karts, characters, contact or teams. Omit `--laps`, `--screenshot`, `--local-player`
and `--headless`. The host and clients may mix loose and packed collections.

For two local drivers, run `openkart run --content DIR --local-player`.
Both drivers use the selected kart and character. Two free slots must fit
the kart with clearance on the road. The desktop checks both before racing. The karts can collide. P1 uses the default controls
on the left and P2 uses the [numeric keypad](../../README.md) on the right.
Each half has its own chase camera, lap timer, speed, boost gauge and
driving cues. Your minimap shows you in gold and the other kart in white.
The first finisher's time appears only on their side while the other
driver keeps racing. Esc pauses both drivers while either is racing.
Press Esc again to resume, or choose Retry or Leave from the pause menu.
Once both drivers finish, the results show both times and ranks. Press
Enter to retry or Esc to exit. Holding Esc while resuming will not dismiss
the results. The JSON summary lists
`ranks` in starting order. This option excludes headless runs. Include it in the dry run to validate the grid.

## Update OpenKart

`openkart update --check` compares the running version with the latest stable
[GitHub release](../../README.md#install).
It leaves programs and skills untouched. No Data pack or config file is needed.

`openkart update` uses the installer bundled with the CLI to select the platform
archive. It queries the GitHub API and falls back to the release page redirect.
It verifies the archive against the same tag's `SHA256SUMS.txt` and checks the
staged player's version before replacing the running CLI and adjacent
`direct-server`. The installation directory must be writable. It skips
downgrades and leaves PATH, Data, settings, profiles and saves alone.
Older builds without this command can use the [installer](../../README.md#quickstart).

Even when the CLI is current, `update` refreshes existing skills using the
installed version. Use `openkart update --skills-only` to retry that step
offline. See [skill upgrades](#skill-upgrades) for the locations and edit policy.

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

`openkart update` looks for existing OpenKart skills at the user and current
directory locations in the table above, plus the older `~/.codex/skills` path.
Run it from the project root for a
project install. Add `--skills-dir DIR` for each custom directory containing
an `openkart` folder. It does not install skills into empty locations.

The installer records bundled file hashes in `openkart/.openkart-files.json`.
During refresh, unchanged files keep their timestamps, missing topics are
restored, and locally edited files are kept with a warning. Copies from
5.3.0 are recognized by their original file hashes. Unknown older entries
are skipped. Back those up before migrating or using `skills install --replace`.
Reload the agent's skills after updating.

For older builds check `openkart skills install --help`. The 5.2.0 release
requires an explicit directory. To uninstall, remove only the installed entry
and reference pages, preserving any unrelated files.

## Local catalog and garage

To populate a speed selector, query the selected pack once and read `speeds`
and `defaultSpeed` from stdout. The first command below describes the output
without opening a pack. The second returns the actual choices.

```sh
openkart schema --command api.catalog.pack --json
openkart api catalog pack --client "/path/to/Data" --region cn --json
```

Machine catalog commands take one source, `--client` for Data or `--content`
for a static collection, and one explicit locale from `cn`, `kr`, `tw`, `en`, `zz`. Equipment tables and tuning require Data. Catalog queries skip YAML,
personal records and saved searches. Success writes a single JSON value and newline to stdout.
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
  Search sorts by match quality and keeps the display order for ties.
  `total` counts all matches before pagination. Start at offset zero. Pass `nextOffset` as `--offset` until null.
  The default page size is 20 and maximum is 100.
- `export` requires at least one explicit `--kind`. Repeat for distinct kinds.
  `openkart.catalog-export/1` contains ordered `groups` of `kind`, `items` and `total`.
  Each group repeats its full matching count in every batch. Compare the cumulative item count per kind to that total when the cursor is null.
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
  When changing models or starting from a player without a selected kart,
  compilation looks up the destination in the active garage. Override it with
  `--profile FILE`. With no active profile an unbound input can start a new build.
  Same-model edits use the inline profile unless you supply `--profile` or `--config`.
  The configured default and explicit model use the same parked upgrades.
  Changing rows for the same model retains its parts.
  Supply the exact inline profile returned by `api profile read` for that file.
  Omitted progression fields come from the destination kart. If the revision
  changes, read and compile again before submitting the patch.
  Inspect `schema --command api.tune.compile` for types. The result is an
  ordinary profile patch binding the chosen model and row. Compilation
  validates the garage without writing. Submit it with `api profile patch`
  and the source profile revision. Full race validation is separate.

For player changes see [direct profile edits](../../tutorial/player-profiles.md#direct-profile-edits).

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

In `run`, `session` and `share.make`, the `--speed`, `--mode` and `--era` flags
link to pack-specific choices through `valuesFrom`. For example, the `--speed`
flag includes this object alongside its cross-pack `enum`.

```json
{"valuesFrom":{"command":"api.catalog.pack","field":"speeds","defaultField":"defaultSpeed"}}
```

Resolve `command` as a dotted command path. Read `field` and the optional
`defaultField` from the returned pack document. On older builds without
these links, look for `api.catalog.pack` in the index. Validate the selected
combination with `api race plan` or `run --dry-run` before launch.

Machine commands always run with JSON and without prompts. The
`--json` and `--non-interactive` switches are optional. Use plain `--help`
for human help or add `--json` for discovery. Use `--config` with `api config`, `api profile read` or `api tune compile`.
For profile reads and cross-model compilation, `--profile FILE` wins. Otherwise
the CLI uses the profile selected by `--config`, then `OPENKART_CONFIG`, then
`~/.openkart/config.yaml`. Relative profile paths resolve beside the YAML file.
If the selected file is missing or invalid, the command fails without trying
another profile. Profile creation and patching require explicit target paths.

### File documents

- `config read` returns `openkart.config-read/1` with the explicit YAML
  settings in `config` and a `revision`. References remain literal. Missing
  files fail. No settings are merged in.
- `config create` accepts a [settings mapping](../../tutorial/configuration.md#complete-config-schema)
  in YAML or JSON. Supply one nonempty path (`client` or `content`) and a `region`, including
  `auto` if desired. Other sections are optional. The file contains only the
  supplied settings. Referenced paths are never opened.
- `config set-profile` checks the selected profile and any existing garage, then writes an absolute
  reference. `--clear` removes the reference without following it. Other YAML
  bytes, comments and line endings survive. Edit complex YAML manually if
  the top-level key cannot be changed safely.
- `profile read` defaults to the active profile and returns `openkart.profile-read/1` with a typed `profile` and
  a `revision`. `profile create` accepts the existing JSON file format.
  A partial profile needs only `{"format":"openkart.profile/1"}`.
- `profile patch` is the sole API for editing an existing profile. Supply a
  JSON object such as `{"schema":"openkart.profile-patch/1","set":{"kart":"EXAMPLE"},"unset":["riderColor"]}`.
  Both collections are required and at least one must contain an operation.
  Use canonical top-level fields or `equipment.FIELD`. A value replaces the
  complete field. Use the exact JSON types listed by
  `schema --command api.profile.patch --json`. Null assignments, unknown,
  repeated or overlapping paths, aliases and format changes fail.
  Setting `kart` selects the destination garage build. For other paired selectors with a pinned counterpart, explicitly set or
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
`revision` (null for creation), the planned `resultRevision` and
`changes` with `path`, `before` and `after`. An empty path denotes the whole
new document. Null denotes absence in a field change. `validation` is
`offline`. A dry run takes no lock and writes nothing. It cannot test write
permissions. `changed` reports a difference and `committed` records an actual
write. Repeating an equivalent change preserves the original bytes and
timestamp.

Profile reads return the selected kart with its garage equipment applied.
The saved profile keeps the model ID and rider equipment. The revision covers
both files, including changes to the garage alone. Legacy inline vehicle
equipment moves to the garage on a player or vehicle edit. Existing entries
for the exact key take priority. The optional `kartBindings` object in a
generated patch maps old names and row keys to canonical models. Keep it
intact when replaying the `explanation.patch` object from
`profile edit --dry-run --json --explain` or the full output of `api tune compile`. Conflicting builds under different keys stop the edit.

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
to `client` (set only), `defaults`, `video`, `audio`, `controls.active` or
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
omit local bindings, records and scripts. `share make` prints a single plain-text token. Pass that line directly to
`share decode TOKEN` for a JSON race specification or to `run --share TOKEN` for replay.

## Offline KSV

Inspect lists zero-based riders and stamp counts. Duration uses the last
stamp and playback offset. Sample accepts milliseconds from zero through
the selected rider's duration. The response distinguishes recorded status,
derived pose and unavailable input or telemetry. No personal text is returned.
Limits are 8 MiB on disk, 4 MiB decoded, eight riders and 65,536 total samples.

## Choosing what persists

| Lifetime | Store | Effect |
| --- | --- | --- |
| One run | Explicit options with `--one-shot` | Uses built-in defaults and the supplied pack. Reads an explicit profile only when requested. |
| Default on this computer | [YAML configuration](#openkart-config) | Holds pack paths, video, audio, controls and the active profile reference |
| Reusable driver | [Profile JSON](../../tutorial/player-profiles.md) | Holds nickname, kart, character and equipment. Switching the default changes the YAML reference. |
| Last free race | `run --remember` or the free race menu | Restores track, kart, character, speed and laps with the current profile and settings. Inspect with `openkart progress --last-race --json`. |
| Lessons and story | [Local progress](#local-course-progress) | Tracks course passes and story history by pack and player. Inspect with `openkart progress`. |
| Portable race | [Share token](#exact-races-and-sharing) | Carries the selection. Each player supplies local assets. |

Use `profile use` to switch the default without rebuilding the YAML. The
config must already exist. The command validates the specified profile,
stores an absolute path and preserves unrelated bytes. Use `--clear` to
remove the reference. Preview with `--dry-run`. Edit the top-level
`profile` key manually for unsupported layouts such as anchors, flow
mappings or multi-document YAML.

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
Use `openkart config set --client DIR` to correct the Data directory. Both this
shortcut and the `client` key in a settings patch check for a readable `aaa.pk`
and store an absolute path. Run `openkart run --dry-run --one-shot --client DIR`
to check actual race preparation before saving. Relative `client` paths in the YAML file are resolved against the directory
containing the config file. See the
[configuration guide](../../tutorial/configuration.md) for every YAML key and
default.

## `openkart run`

Runs a race from the local pack. `openkart [OPTIONS]` without a subcommand is
the same as `openkart run [OPTIONS]` for live races.

Use `openkart run --dry-run` with the **complete** intended arguments, including
`--local-player` or `--headless --ticks N` when applicable. Inspect the JSON
`race` and `execution` fields. Only remove `--dry-run` to start the same setup.
For desktop previews, `execution.desktop` reports the resolved width, height,
fullscreen, vsync, the active controls profile and `fpsLimit` (integer FPS or
`null` for unlimited). `sources.fpsLimit` distinguishes an explicit CLI choice
from the default. For headless
runs the field is null. Repeat piped inputs. The command validates CPU initialization and local driver
admission without advancing ticks, creating a window or exporting a recording.
It cannot verify GPU rendering, keyboard input or output file permissions.
`desktopVerified` is false. `officialPb` reports rule eligibility, whereas
`records: "off"` describes the preview only. Set `--records off` explicitly
for live runs that should avoid personal records, or use `--one-shot`.
Use `share make` separately for a token.

To test saved settings, run `openkart run --dry-run --config "week end.yaml" --laps 5`.
Omit `--config` to check the active configuration. Keep inherited flags out of the command.
A JSON driver profile holds the loadout. YAML owns the default track and video settings.

| Preview field | Meaning |
| --- | --- |
| `sources.config` | `loaded`, `absent` or `skipped` with `--one-shot` |
| `sources.profile` | Explicit file (`cli`), YAML reference (`yaml`), share token (`share`) or `none`. The resolved driver still appears in `race.profile`. |
| Other `sources` keys | Winning input layer. An explicit value stays `cli` even when equal to YAML. Kart and character selectors precede equipment row resolution. See `race.profile` for the final loadout. |
| `selectedParts` | Each slot chosen with `--parts` has an `itemId`, `tier` and `rarity`. Without this flag the field is null. Numeric values in `race.profile.equipment.xunParts` are item IDs. |
| `scope.localDrivers`, `scope.distinctLoadouts` | Both local drivers use the same kart, character and equipment. |
| `scope.share` | Portability of the race selection and fields carried by a token. It omits the second seat, controls and display settings. |
| `scope.recording` | Number of riders requested for export. Only the primary driver can be recorded. Check settlement and the file after racing. |
| `scope.launchRecords` | Requested live access (`off`, `readOnly`, `readWrite`). Eligibility still applies. The preview never checks for a saved best ghost. |

See [generated conflicts](commands.md#run-constraints) or `openkart schema --command run` for flag pairs and the resolved mode required for local play.

For regular infinite boost on modern packs, use `--speed standard --mode infinite-boost`.
This keeps the standard boost duration. Reserve `--speed infinite` for extra-long boosts.

```sh
openkart run --track YOUR_TRACK --kart YOUR_KART --character YOUR_CHARACTER
openkart --speed standard --mode infinite-boost --controls wasd
openkart run --track YOUR_TRACK --nickname "Snow Rider"
openkart run --headless --ticks 300 --track YOUR_TRACK
```

### Choose the race inputs

See [run options](commands.md#openkart-run) for the full syntax. Select one
source, either a Data folder containing `aaa.pk` or a [static collection](#static-content-v1).
Use [`api catalog pack`](#local-catalog-and-garage) to discover speed grades.
Omitting `--speed` can inherit saved settings. Use `--speed auto` to request
the pack default explicitly. Modern packs normally use
`standard` and classic packs use `l1`. Laps come from the track unless overridden.

Use `--nickname NAME` to name the primary local driver for a race, including
offline story missions. The race uses the command-line nickname first, then
the active profile's nickname, then `openkart`. The name appears in the
rankings and is saved in new KSV recordings. It can have up to 128 UTF-8 bytes
on one line. Share tokens omit the nickname.

Use `init` to create a profile and `edit` to change its nickname. Pass an empty
string to clear it.

```sh
openkart profile init player.json --nickname "Snow Rider" --kart YOUR_KART --character YOUR_CHARACTER
openkart profile edit --profile player.json --nickname "Nova"
openkart profile edit --profile player.json --nickname ""
```

Pass `--profile player.json` to load it for a race or use
`openkart profile use --profile player.json` to make it the default.

With an active profile, supply any missing kart or character. A single-race
override leaves the profile unchanged. `--no-profile` skips the configured
profile and `--no-loadout-defaults` skips the two YAML equipment layers.
For [equipment JSON](../gameplay/race-equipment.md), pass the bare object as a file or
on stdin with `-` (1 MiB). A shortcut for parts, level or a flying pet can
infer a unique catalog row. For multiple matches choose a listed row explicitly.
See [legacy stock input](../gameplay/p872-stock.md) for vehicle overrides.

See [defaults by speed](../gameplay/driving-eras.md#defaults-by-speed) and
[record and share compatibility](../gameplay/driving-eras.md#records-and-sharing).

Selecting a different kart with `--kart`, `--kart-item-id` or `kartItemId` in
`--race-equipment` loads that kart’s own garage build and keeps the rider’s gear.
This also applies to an explicit `--profile FILE` with `--one-shot`.
To ignore the destination kart’s saved upgrades, add `--no-inherited-performance`.
The CLI applies the garage performance reset in memory before explicit race equipment.
Selecting a model with `--kart` also drops the inherited kart row. Driver, pets and
cosmetics remain subject to pack compatibility. Check `scope.ignoreInheritedPerformance`
and the final `race.profile`. A validated `race.profile` can serve as the input
to `api profile create` when creating a new driver file.

### Local course progress

`openkart lesson` lists courses and first completion times.
Use `openkart lesson play` to select a row number or full course ID in the
terminal. Invalid or unavailable choices leave the prompt open. Enter `q`
or end input to quit. Add `--check` for a preparation check only.
For scripts, use the displayed
`exam-XX` (hexadecimal) or `school-N` (decimal) with `--check` to prepare the
session and desktop scene without running the GPU or writing progress. Omit
`--check` to play. Selectors for karts and characters are exact IDs. Explicit
values take priority. P3563 reads the player's `kartId` from the course before
profile and YAML defaults. A missing or zero ID uses `practiceKart.kartName`
(`practiceV1` in the CN pack). Duel opponents have their own equipment.
Other courses use profile and YAML defaults, falling back to `practiceR4` for exams or
`monster10` for school. The fallback rider is `dao`.
The course line includes the selected kart ID. Some older courses have no
persistent grade or progress.

Use `openkart lesson tutorial` or enter `tutorial` in the lesson picker for
the introductory group. The P3563 CN group runs `school-1` and `school-2` in
separate windows with the same profile and explicit overrides. Use
`openkart lesson tutorial --check` to prepare both without saving progress.
Only a pass in the current attempt advances the group. Retry or exit on
failure. Closing the window ends the sequence.

During a P3563 school run, Esc pauses or resumes the lesson. Once the
five-second result animation ends, press Enter to retry or Esc to exit.

The active profile stores completed missions, first course clears and license grades
under `progress`, grouped by the pack index digest. Moving this profile keeps
the embedded progress. For an existing profile without progress for this pack,
OpenKart reads its old files under `~/.openkart/progress/` and includes both
sets of results the next time it saves progress. The old files remain intact.
Without a profile, the config path and pack still identify the local history.
Creating a profile from the menu carries over this pack's guest results.
To check another profile, run `openkart progress --profile "player.json"` with
the same profile path used for the race. Use `openkart progress --no-profile`
for the history tied to the configuration file. Supply the same `--client`
and `--config` paths if you overrode them when playing.

Ordinary desktop story sessions cache the last mission separately by config,
pack and player path. Guests have their own history. Old shared resume files
without a player identity are ignored. The menu keeps the selected player
until you reopen it or create a player. Progress, lesson and story queries
read player data independently of the garage. Selecting a new profile checks
its garage first. A missing garage is valid.
Headless runs, screenshots, external sessions and `--records off` skip story
history. Use `--story resume` to restart at the beginning of the last mission.
`--story play` marks blocked missions, accepts `b` to go back and `q` to exit.

### Story queries and launch

Use `openkart run --client DATA --story list` to list chapters. Pass a returned
`querySelector` to `--story` to inspect a chapter or one step without launching.
The forms are `list:CHAPTER` and `list:CHAPTER:STEP`. A step with status `defined`
lists the difficulty IDs from its mission definition. This does not verify track assets.
Steps marked `requires_multiplayer` have no standalone race. Check `missing_level`
and `definition_error` before choosing a mission.

Passing a level's `launchSelector` starts a race. The syntax is `CHAPTER:STEP:LEVEL`.
Omitting the level selects ID 0. For a lookup keep the `list:` prefix.

### Local and direct multiplayer

`--local-player` requires `time-attack`. Replays reserve their starting slots and remain non-colliding. Explicit `--record` exports are separate from solo bests.
It cannot be combined with `--headless`, `--story`, `--plan`, `--share` or `--connect`.

Use [direct race setup](../../crates/direct/README.md) for the server and invitation commands.
`--invite`, `--pin` and `--rules` require `--connect`. Use a matching server build.
For manual file joins use an exact track ID. Verify the server fingerprint independently and keep
the invitation private. A successful connection updates the file for reconnects.
For client data, the room fixes the region, speed, laps and rules. Set `rider` for a shared
loadout or `riders` for one kart, character and equipment selection per driving
seat in invitation order. Every participant needs the same rules file.
Set each driver's nickname with `riders[].nickname` in the room rules.
Missing or blank names use the fixed invitation seat (`Player 1`, `Player 2`, etc.).
The same list goes to drivers and spectators.
Omit local overrides, including `--era`, `--mode`, `--profile`, `--ghost`,
`--record`, `--records`, `--records-dir` and `--nickname`. Direct play also rejects
`--local-player`, `--story`, `--plan`, `--share`, `--headless` and `--screenshot`.
The race continues while a window is unfocused. With P3563, spectators start with a view of
the grid. Use 1–8 to follow a race position, Space to toggle tracking the
driver, and 0 to return to the grid view. See the [direct race guide](../../crates/direct/README.md).

### Display settings

`--fps-limit` caps native window redraws for the current launch. Choose
`60`, `90`, `120`, `144`, `180`, `240`, `300`, `360` or `unlimited` (default).
For example, `openkart run --vsync off --fps-limit 120` requests at most
120 FPS on average. The cap leaves physics and replay speed unchanged.
Vsync defaults to on and may impose a lower ceiling. Omitting the cap or
using `unlimited` leaves vsync unchanged. With vsync on, the window reports the
detected refresh rate and cap on stderr at startup only if a numeric cap
exceeds the refresh rate rounded to the nearest Hz. For example, a 60 FPS
cap on a 59.94 Hz display produces no warning. The notice is skipped if
the OS does not report a refresh rate.

Use it with desktop `run`, `session` or `replay play`. Hosted sessions use
`--render-fps` instead. Headless runs, strict plans and share creation
exclude the cap. Config files and share tokens do not store it.

On a 60 Hz display, try `openkart run --vsync off --fps-limit 120` if input
latency matters. At a steady 120 FPS, the game can render a new frame about
every 8.3 ms while the display refreshes every 16.7 ms. A newer frame may
be ready at refresh time, so steering and drifting may feel more responsive.
The cap can save GPU work if the game would otherwise exceed 120 FPS.
Switch back to `--vsync on` if tearing interferes with play.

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

### Selection and execution

- Without a profile, if a selector is absent from both the command and configuration, OpenKart uses the
  first available asset of that kind in the local pack. If the pack has no
  assets of that kind, it exits with an error.
- Selectors are matched against asset IDs case-insensitively, then against
  localized display names case-insensitively. Explicit asset and cosmetic
  flags also accept ordered keywords as in `openkart list tracks --search QUERY`.
  See [keyword selection](../../tutorial/getting-started.md#keyword-selection)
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

### Desktop controls and sound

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

### Personal bests, ghosts and recordings

An ordinary desktop race can read and update personal bests. Headless runs,
captures and controlled sessions default to records off. To disable all PB
access, use `--records off`. Turning off ghost playback alone leaves PB saves
enabled. A best-ghost challenge needs local access. A KSV path reads the
supplied replay and disables PB saving. An explicit [recording](../integration/viewers.md#recording)
can still export a new KSV on the first completed live race. Preview and
launch both reject an existing target.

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
  [tutorial/configuration.md](../../tutorial/configuration.md).

## `openkart list`

Choose [tracks](commands.md#openkart-list-tracks), [karts](commands.md#openkart-list-karts),
[characters](commands.md#openkart-list-characters) or [equipment](commands.md#openkart-list-equipment).
An explicit source and region together skip ambient YAML. An explicit
`--config` is still read. Static collections have no equipment catalog.
Use `--search` for ranked matches. Exact IDs take priority over display names,
compact forms, substrings and skipped characters.

Human output prints one asset per line. When a localized display name exists it
is printed after the ID, aligned to the widest ID in the result; otherwise the
row contains the ID only.

For client packs, the menu, player list and catalog API use the same display
order. Tracks follow the region's `selectTrackEx` theme tabs, then the localized
track table and the common track table. Vehicles, characters and equipment
follow `itemDictionary.xml` where available. Remaining registrations follow
ItemTable order. Shared models appear at their first matching position.
Unlisted assets remain available with ID as the final tie-breaker. These
display rules leave race defaults and equipment resolution unchanged.
Static content collections keep their qualified ID order.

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

1. Use `openkart config path` to locate the active file. `openkart config show`
   includes built-in defaults even when the file does not yet exist.
2. For a new file use [config init](commands.md#openkart-config-init) with
   either `--client` or `--content`. It creates parent directories and refuses
   to replace an existing file.
3. For an existing file use [config set](commands.md#openkart-config-set)
   or [configuration transactions](#configuration-transactions). Preview the
   change, apply it to the intended revision and read the result back.

The [configuration guide](../../tutorial/configuration.md) covers YAML keys,
audio and video defaults, key bindings and validation. Set laps per race.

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
