If `openkart` is missing from `PATH`, first check the one-click install path:
`$HOME/.local/bin/openkart` on macOS/Linux or
`%LOCALAPPDATA%\OpenKart\bin\openkart.exe` on Windows. Check
`OPENKART_INSTALL_DIR` instead when set. Windows `install.ps1` adds the
directory to the user `PATH` (open a new terminal); POSIX `install.sh` only
prints a `PATH` hint, so add it to `PATH` and reopen the terminal or export it
in the current shell.

Use `openkart schema` for the installed command index. Inspect just the
relevant dotted path, e.g. `openkart schema --command api.race.plan`.
Use `openkart --help` and subcommand help for player options. Replace
example paths, IDs and the example region `cn` with local values.

## Decide what the player wants

Default to one race. Use temporary arguments or an inline spec. Never create,
export, overwrite, edit or activate a profile, change YAML/defaults, remember a
selection, record a replay or write personal bests unless the player explicitly
asks for that effect. A failed write is no reason to retry elsewhere for a race.
Launching does not imply automation, control takeover, capture or a finish.

- “车模” may mean a car model. Ask whether the player means the model or
  “车膜” (wrap) before choosing. There is no separate model accessory slot.
  Confirm unresolved variants, ties and subjective choices. For “满级” set
  only the level. Do not unlock research or allocate points on the player's behalf.
- Start with isolated discovery using
  `openkart api catalog list --client DATA --region cn --kind karts --search QUERY`.
  Try `NAME20周年` for an anniversary or `NAME轮胎印` for a skid mark,
  replacing `NAME` with the player’s search term. If dropping 限定版 yields a
  suggestion, match is null and candidateReason is editionSuffixRemoved.
  Confirm the variant and any ambiguous kartItemIds before using exact IDs.
  For player lists use `openkart list tracks --client DATA --region cn --search QUERY`
  or `openkart list karts --client DATA --region cn --search QUERY`.
- Look up equipment tags with `openkart schema --command api.catalog.list`.
  Use one exact tag per query, e.g.
  `openkart api catalog list --client DATA --region cn --kind equipment --category flyingPet`.
  For 尾焰 search 加速器特效 under partsBoosterEffect12.
  For compatible choices inspect
  `openkart api catalog tuning --client DATA --region cn --kart-id KART --kart-item-id 1603 --section appearance`
  or `openkart tune show --client DATA --region cn --kart KART --kart-item-id 1603 --section parts`.
  Other sections include skills (budgets from level zero). Tune show inspects
  choices, profile show inspects saved data. Never infer rarity or color from IDs.
- For automation, prefer entries marked `openkart.cli/1`. They never prompt.
  Parse one JSON value on stdout on success. On failure read
  `openkart.error/1` on stderr and branch on `exitCode` and `code`.
  Entries marked `legacy` have individual stream contracts, even when
  they can print JSON.

## Static content on Unix

Use `openkart content validate DIR` for a loose tree and its pinned dependencies.
Inspect loose or packed content with `openkart list tracks --content DIR --json`
and `openkart check --content DIR`. Select qualified IDs when a short ID has
multiple matches. Use `openkart run --content DIR` for the desktop race or
add `--headless --ticks 300` for a CPU smoke test. Content races keep
records and ghosts disabled and ignore the ambient player configuration.

## Check or run a race

Set DATA to an authorized Data directory containing aaa.pk. These POSIX
examples use this build and sample CN P3563 choices after confirmation.
Replace them with exact local values. Check `openkart run --help` when builds
differ. Only use --kart-item-id on race commands that advertise it. Older
versions can use the strict plan below or kartItemId inside --race-equipment.

```sh
set -- --one-shot --client "$DATA" --region cn --track village_R01 \
  --kart cottonXUN_20year --kart-item-id 1603 --character bazzi \
  --color 1 --skid-mark 3 --exhaust 24 --wrap partsCoating12:17 \
  --flying-pet 130 --parts top --level max
openkart check --explain "$@" && openkart run "$@"
```

Use the block in a fresh shell. For a windowless smoke test append
`--headless --ticks 400` to the run command. Ticks include countdown.
One-shot requires either --client or --content and skips YAML, profiles, remembered choices,
ghosts and personal records. It cannot record. Ordinary desktop defaults can
update PBs. With requested saved settings pass --ghost off --records off and
omit --record. The two flags --no-profile and --no-loadout-defaults alone
still read YAML. Share tokens from `openkart share make` omit local paths
and record policy. Keep them private. To repeat a one-shot check, reuse the
same explicit options or replace DATA or CONTENT in its suggested command
with the same quoted directory. Keep --one-shot. Omit --config in every position.
Never initialize a config just to supply a missing client.

For a static content v1 collection, use the same source for discovery and play.
Use `openkart list tracks --content CONTENT --region cn --json` and the
corresponding kart and character lists. Then use
`openkart check --one-shot --content CONTENT --region cn --track TRACK --kart KART --character CHARACTER`.
Use qualified IDs for a plan. These collections have no equipment or tuning
tables. Omit the row, parts, level and pet options.

For complex builds pass **only the equipment object** to --race-equipment
(FILE or piped -, no schema key). See `openkart schema --protocol openkart.race-equipment/1`.
For example, replace the row and build flags with this input. Pipe the same
object again for run. Use named fields for parts, progression and each skill.
Piped input and one-shot files reject positional arrays in place of objects.
A literal file named - can be read as ./-.

```sh
printf '%s\n' '{"kartItemId":1603,"colorId":1,"skidMarkId":3,"flyingPetId":130}' |
  openkart check --one-shot --client "$DATA" --region cn --track village_R01 \
    --kart cottonXUN_20year --character bazzi --race-equipment - --explain
```

Supply a matching row for pets or performance. Do not repeat a row, flying
pet, Xun parts or progression in both JSON and shortcuts. Appearance flags
override JSON. Xun parts replace the whole field. Top selects the lowest
rarity number then highest tier in each of four unlocked slots. A tie needs
explicit SLOT=ID choices. Max uses the pack level budget table and keeps
inherited skills and research, starting empty on a fresh build. Other
generations need their own equipment fields. Check validates initialization,
not desktop visuals. A selected flying pet may be hidden. A still cannot
confirm moving effects. For regular infinite boost on modern packs use
--speed standard --mode infinite-boost.

Use `openkart run --client DATA --story list` to inspect local story chapters,
then `openkart run --client DATA --story play` to enter one. A direct room join uses
`openkart run --client DATA --track TRACK --connect HOST:PORT --invite FILE --pin HEX`;
include `--rules FILE` when supplied by the room. Keep invite files private.
Only on request, save a KSV with
`openkart run --client DATA --track TRACK --record FILE --ghost off --records off`. Inspect it with
`openkart api replay inspect --file FILE`, and view it with
`openkart replay play FILE --client DATA`.

### Strict plan with no local files

A race spec wraps an optional inline profile (format openkart.profile/1).
A profile patch from api tune compile cannot be passed as equipment or a plan.
This POSIX example keeps the complete plan in memory. Use non-terminal stdin
up to 1 MiB. Run the last command only when the player asks to launch.

```sh
spec='{"schema":"openkart.race-spec/1","trackId":"village_R01","kartId":"cottonXUN_20year","kartItemId":1603,"characterId":"bazzi","ghost":"off","profile":{"format":"openkart.profile/1","equipment":{"colorId":1,"skidMarkId":3,"partsBoosterEffect12Id":24,"partsCoating12Id":17,"flyingPetId":130,"xunParts":{"engine":30,"handle":30,"wheel":30,"booster":30},"xunProgression":{"level":5,"research":1,"skills":[{"id":0,"points":0},{"id":0,"points":0},{"id":0,"points":0}]}}}}'
plan=$(printf '%s\n' "$spec" | openkart api race plan --client "$DATA" --region cn --input -) &&
  printf '%s\n' "$plan" | openkart api race simulate --client "$DATA" --input - --ticks 400
```

After both commands succeed, launch in the same shell.

```sh
printf '%s\n' "$plan" | openkart run --client "$DATA" --plan -
```

Strict desktop launch accepts --plan and exactly one source (--client or --content). It ignores player
settings and disables records and ghosts. Use the returned JSON outcome.
For a file-based caller follow these steps.

1. Point the client at the local Data directory containing `aaa.pk`.
   Use `openkart api catalog list --client DATA --region cn --kind karts`
   with an explicit locale. Follow `nextOffset` with the same query and
   check `catalogRevision` before combining pages. Keep qualified IDs.
   Use `kartItemIds` to disambiguate model rows.
2. Build a spec from `openkart schema --protocol openkart.race-spec/1` or
   decode a shared race with `openkart api share decode --input TOKEN_FILE`.
   Revalidate locally with
   `openkart api race plan --client DATA --region cn --input SPEC`.
3. Keep the entire successful plan and use
   `openkart api race simulate --client DATA --input PLAN --ticks 300`.
   Launch with `openkart run --client DATA --plan PLAN`.
   On `stale_plan`, resolve and plan again. Report `outcome` and warnings.
   A `tickLimit` result does not establish a finish. For a race screenshot
   inspect `openkart schema --command api.race.capture`. For a single asset
   use `openkart schema --command api.render.preview`. Choose a new absolute
   PNG path and verify the artifact.

## Change settings or a profile

Only proceed on an explicit persistence request. Locate the configuration
with `openkart config path`. Inspect a saved profile with `openkart profile show`.
Confirm the exact target before creation, export, overwrite or changing defaults.
`openkart config set` accepts only the keys in `api.config.patch`; it cannot
set `client` or `region`. `config init` creates a config. Review any YAML edit
to an existing config before applying it.

1. Identify the exact file. Read it with
   `openkart api profile read --profile FILE` or
   `openkart api config read --config FILE`. Inspect the patch shape with
   `openkart schema --command api.profile.patch` or
   `openkart schema --command api.config.patch`. For garage choices,
   `openkart schema --command api.tune.compile` describes how to turn
   a profile and exact catalog choices into a patch without writing.
2. Preview the intended changes, e.g.
   `openkart api profile patch --profile FILE --input PATCH --dry-run`.
   Use an absolute target. Review the diff and check that `revision` still
   matches the source read. For an authorized write use the same input with
   `openkart api profile patch --profile FILE --input PATCH --if-revision REV`.
3. Verify `changed`, `committed` and the resulting file. On conflict, lost
   output or an error with `committed` true, reread before retrying. Offline
   validation leaves pack compatibility to `openkart check --profile FILE`.

## Replays and integrations

Use `openkart api replay inspect --file FILE` offline before sampling a KSV.
Rider indices start at zero and times are milliseconds. For desktop viewing
use `openkart replay play FILE --client DATA`. For hosted control inspect
`openkart schema --command session`. Events and GPU preview need separate
transports. See `docs/session.md` and `docs/preview.md` in the matching
release or checkout. File transactions and stream details are in
`docs/cli-reference.md`.
