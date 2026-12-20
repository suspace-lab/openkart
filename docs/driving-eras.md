# Driving eras

[简体中文](driving-eras.zh-CN.md) · [CLI reference](cli-reference.md#openkart-run)

## Defaults by speed

Choose a speed and leave the era on `auto`. OpenKart resolves the speed first,
including any command-line override, shared setting or pack default.

| Speed grade | Effective era | Stock policy |
| --- | --- | --- |
| `standard`, `infinite`, `s0`, `s4`, `s5`, `s8` | `modern` | Current pack body and speed baseline, without historical overrides |
| `s1`, `s2`, `s3` | `peak` | Per-kart handling and pack-specific stock rules |
| `rookie`, `beginner`, `l3`, `l2`, `l1`, `pro` | `origin` | Original controls and classic stock rules |

The pack determines which speeds are available. Only S1–S3 have matching
historical S-series stock rows. S0 is a slow modern channel. The `infinite`
speed and the `infinite-boost` race mode are separate settings. Only the speed
selects the era.

## Advanced comparisons

To compare the same kart and speed across eras, run `openkart run --speed s1`
and then `openkart run --speed s1 --era modern`. An explicit era overrides the
table above. You can also use `--era` after `session` or `check` or in the shorthand
`openkart --era modern`.

| Era | Handling and camera | Stock parameters |
| --- | --- | --- |
| `peak` | Controls and camera follow the kart family, including any pack-specific input profile | Pack-specific rules choose historical rows or the current body |
| `origin` | Original steering and classic physics, standard camera | Matching classic rows for `beginner`, `l3`, `l2`, `l1` on supported packs |
| `classic` | Releasing the opposite key restores the held direction, standard camera | Matching S1–S3 rows |
| `wide-pack` | Transformation force follows the animation, wide camera | Current pack body |
| `wide` | Same animation timing and wide camera as `wide-pack` | Matching S1–S3 rows |
| `dual` | Later steering and dual boost on supported karts, adaptive camera | Matching S1–S3 rows |
| `modern` | Later steering, supported dual boost and instant gauge features, extended camera | Current pack body and speed baseline |

If a historical row is missing, the pack body and speed baseline apply.
Where classic stock requires an exact row, the fallback disables PBs and
ghosts. Era selection leaves equipment and kart hardware capabilities intact.

## Records and sharing

PBs and best ghosts use the **effective era**. At the same speed and otherwise
identical race settings, `auto` shares records with its explicit equivalent.
S1–S3 keep the existing `peak` directory. Other speeds use the `modern` or
`origin` directory because the rules can differ from `peak`. Use `--era peak`
to revisit those earlier records. Existing directory names are preserved.
Distinct policies stay separate even if one kart happens to drive identically.

The race summary reports the effective era. The `race.era` field from
`check` and the share token preserve the **selection**. A shared `auto`
follows a new `--speed`, while a fixed era stays fixed. Pass `--era auto` to
restore speed-based selection. Older tokens without an era retain `peak`.

CLI and share inputs still accept `evolution`, `evolution-plus` and `adaptive`. Output uses `wide-pack`, `wide` and `dual` respectively. Rust constructors, RL v1 and Python use the same `auto` default as the player CLI.
