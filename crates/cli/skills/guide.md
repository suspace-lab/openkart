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

- For a player's saved setup, locate it with `openkart config path`.
  Player commands can inherit YAML, profile and loadout defaults.
  Use `openkart list tracks --search QUERY` or `openkart list karts --search QUERY`
  to resolve names and aliases. Keep exact IDs and ask about ambiguous choices.
  Omitted selectors can fall back to the first asset. When a kart has multiple
  `kartItemIds`, pass the chosen row with `--kart-item-id` to `tune show` and
  the race command. Inspect the selected garage with `openkart profile show`;
  inspect compatible choices with `openkart tune show --section appearance`
  or `--section parts`. Do not infer color or rarity from a numeric ID.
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

Use `openkart check --explain` with the intended player selectors before
launch. It checks race rules without opening personal records. For a short
windowless smoke test use `openkart run --headless --ticks 300 --records off`
with those selectors. Ticks include countdown. Desktop races can update
personal bests. For regular infinite boost on modern packs, validate with
`openkart check --speed standard --mode infinite-boost`. The infinite speed
grade gives longer boosts. For isolated runs, set `OPENKART_GHOST_DIR` to a
fresh directory and pass `--ghost off --records off`.
Use `openkart share make` to produce a readable token for the selected
race. It omits local paths and records.

Use `openkart run --client DATA --story list` to inspect local story chapters,
then `openkart run --client DATA --story play` to enter one. A direct room join uses
`openkart run --client DATA --track TRACK --connect HOST:PORT --invite FILE --pin HEX`;
include `--rules FILE` when supplied by the room. Keep invite files private.
Save a new KSV with `openkart run --client DATA --track TRACK --record FILE`, inspect it with
`openkart api replay inspect --file FILE`, and view it with
`openkart replay play FILE --client DATA`.

For reproducible runs, use an explicit plan. This bypasses saved settings
and personal records.

1. Point the client at the local Data directory containing `aaa.pk`.
   Use `openkart api catalog list --client DATA --region cn --kind karts`
   with an explicit locale. Follow `nextOffset` with the same query and
   check `catalogRevision` before combining pages. Keep qualified IDs.
   Use `kartItemIds` to disambiguate model rows.
2. Build a spec from `openkart schema --protocol openkart.race-spec/1` or
   decode a shared race with `openkart api share decode --input TOKEN_FILE`.
   Revalidate locally with
   `openkart api race plan --client DATA --region cn --input SPEC`.
3. Save the entire successful plan and use
   `openkart api race simulate --client DATA --input PLAN --ticks 300`.
   On `stale_plan`, resolve and plan again. Report `outcome` and warnings.
   A `tickLimit` result does not establish a finish. For a race screenshot
   inspect `openkart schema --command api.race.capture`. For a single asset
   use `openkart schema --command api.render.preview`. Choose a new absolute
   PNG path and verify the artifact.

## Change settings or a profile

Prefer launch options for a one-off race. Use a patch for a persistent edit.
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
