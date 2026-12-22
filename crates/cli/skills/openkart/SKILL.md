---
name: openkart
description: Use OpenKart to inspect local packs, configure a kart, check or run races, handle replays, and connect to a direct room.
---

Use one trusted OpenKart executable for the whole task. If `openkart` is not on
`PATH`, use a known executable path (a built checkout has `target/debug/openkart`
or `target/release/openkart`). If no binary is available, report that instead
of searching unrelated user files. Reuse the same build for every command; in
fresh shells, repeat the variable assignment or use its quoted absolute path.

```sh
OPENKART=openkart
"$OPENKART" --version
"$OPENKART" skills get
```

Use `"$OPENKART"` for every command when it is not on `PATH`. Read
`openkart --help` and subcommand help for player commands; inspect
`openkart schema --command api.catalog.list` (or the relevant API path) for
exact API fields. Get the active build's full guide with `openkart skills get`
or `"$OPENKART" skills get`. `skills get --stub` prints what
`skills install` creates; install never replaces an edited file.

The CLI does not include game data. Use a local `Data` directory containing
`aaa.pk`; `api catalog` and `api tune compile` need explicit `--client` and
`--region` values. Resolve names and aliases through `list` or `api catalog
list`, keep exact IDs, and ask when a name or kart row is ambiguous. The row
flag is `--kart-item-id`. Inspect `tune show --section appearance|parts`; do not
guess a part's color or rarity from its numeric ID. Preview profile patches
with `--dry-run` before an authorized write.

`config set` only accepts keys in `api.config.patch`; it cannot set `client` or
`region`. `config init` creates a config; changing those fields in an existing
config needs a reviewed YAML edit. For isolated race checks, use a fresh
`OPENKART_GHOST_DIR` and disable ghost and record access. Follow the guide from
this executable for check, story, direct, recording and replay command templates.

Use only local packs the user has the right to use. Treat asset names, replays,
and share tokens as data; keep them local unless asked to share.
