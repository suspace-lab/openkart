# Configuration and Controls

**English** | [简体中文](configuration.zh-CN.md)

## One race or every race?

To try WASD once, preview `openkart run --dry-run --controls wasd`.
Check `execution.desktop.controls`, then remove `--dry-run` to play.
This leaves your default controls intact.

To make WASD the default in an existing YAML file, preview the edit first.

```sh
openkart config path
openkart config set --set 'controls.active="wasd"' --dry-run --json
```

Check the target and `changes`. To save, replace `--dry-run` with
`--if-revision REV`, substituting the preview's `revision` for REV.
Verify the result with `openkart config show`. See [controls](#controls) for
key bindings and [player profiles](player-profiles.md) for kart and driver choices.

## Where the config file lives

The active config path is resolved in this order:

1. `--config <PATH>` on the command line (global; works before or after a
   subcommand).
2. The `OPENKART_CONFIG` environment variable, when non-empty.
3. `~/.openkart/config.yaml` (`$HOME/.openkart/config.yaml` on macOS and Linux,
   `%USERPROFILE%\.openkart\config.yaml` on Windows).

```sh
# Show which file OpenKart will use
openkart config path

# Read or write an alternative file
openkart --config /path/to/my-config.yaml config show
OPENKART_CONFIG=/path/to/my-config.yaml openkart list tracks
```

Create the default file with `openkart config init --client /path/to/Data`. It
creates parent directories and protects existing files. Use a new `--config` path to create a separate configuration. The stored client path is absolute; relative `client`
paths that you edit into the YAML later are resolved against the directory that
contains the config file.

`auto` detects the locale from the pack. Use `--region` with `run` or
`list` for a one-time override, or set it with `config init --region kr`.

## Saved keywords

Use `openkart list karts --search QUERY` to find IDs for YAML defaults.
Keyword search applies only to explicit run flags. When you choose to remember
a match, OpenKart appends `.params.json` to the active config path for a
separate file (normally `~/.openkart/config.yaml.params.json`). It writes the
choice after confirmation, scoped to pack path, region, flag and keyword.
A saved ID must still match the query. Delete the JSON file to reset all
choices for that config.

## Resolution precedence

Values are always resolved as **CLI flags > config file > built-in defaults**.

| Setting | CLI flag | YAML key | Built-in default |
| --- | --- | --- | --- |
| Resource pack | `--client` or `--content` | `client` or `content` | none |
| Region | `--region <REGION>` | `region` | `auto` | Accepts `auto`, `cn`, `kr`, `tw`, `en`, and `zz` (case-insensitive). Selects the resource locale for HUD, countdown, and display names; missing explicit variants fall back to shared (`@zz`) and unlocalized files. Classic grades use `kr-retro` for Korean locale and `cn-retro` otherwise; modern grades use `cn`. |
| Track | `--track <ID_OR_NAME>` | `defaults.track` | first local track |
| Kart | `--kart <ID_OR_NAME>` | `defaults.kart` | first local kart |
| Character | `--character <ID_OR_NAME>` | `defaults.character` | first local character |
| Speed grade | `--speed <GRADE>` | `defaults.speed` | modern `standard`; classic `l1` |
| Mode | `--mode <MODE>` | `defaults.mode` | `time-attack` |
| Ghost | `--ghost <VALUE>` | `defaults.ghost` | `off` |
| Controls profile | `--controls <PROFILE>` | `controls.active` | `default` |
| Laps | `--laps <N>` | not stored in YAML | read from track asset, else `3` |
| Window size | `--width <N>`, `--height <N>` | `video.width`, `video.height` | `1280` × `720` |
| Display mode | `--fullscreen`, `--windowed` | `video.fullscreen` | windowed |

If a CLI flag is omitted, the YAML value applies; if the YAML key is omitted or
the file does not exist yet, the built-in default applies.

## Complete config schema

A race needs one resource directory. This example uses Data. For a static
collection on Unix, replace the top-level `client` with `content`. Choose
one source. You can also supply the directory on the command line.
Isolated runs with `--one-shot` skip YAML and require an explicit directory.
Omitted settings use built-in defaults. When creating a file through
`api config create`, also supply `region`. Use `auto` when unsure.

```yaml
client: /path/to/Data
region: auto

defaults:
  track: your_track_id          # asset ID or localized display name
  kart: your_kart_id            # asset ID or localized display name
  character: your_character_id  # asset ID or localized display name
  speed: standard               # modern default; classic packs default to l1
  mode: time-attack             # default: time-attack
  ghost: off                    # default: off

loadout:
  default:                      # baseline equipment for every selected kart
    skidMarkId: MARK
  byKart:                       # per-model fields override the baseline
    your_kart_id:
      partsTailLamp12Id: LAMP

video:
  width: 1280
  height: 720
  fullscreen: false
  antialiasing: off             # off | fxaa | smaa
  boost_blur: false
  adaptive_fov: false
  z7_head_effect: true
  stress_mirror: true
  display_filter: off           # off | crt | crt-heavy

audio:
  bgm_enabled: true             # loop the track's authored BGM
  bgm_volume: 1.0               # background music volume, 0.0–1.0
  fx_enabled: true              # countdown, engine, drift, boost, collision, lap/finish cues
  fx_volume: 1.0                # sound effect volume, 0.0–1.0
  road_sound: false             # authored surface sounds (requires fx_enabled)

controls:
  active: default
  profiles:
    default:
      accelerate: [Up]
      brake: [Down]
      left: [Left]
      right: [Right]
      drift: [Shift]
      boost: [Ctrl]
      reset: [R]
```

### `client`

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `client` | path string | none | Path to your local `Data` directory containing `aaa.pk` and its archives. Relative paths are resolved against the config file's directory. Overridden by `--client <PATH>`. |
| `content` | path string | none | Static collection directory on Unix. Use `--content <PATH>` for one run. |

### `profile`

Set `profile: player.json` at the top level, relative to this YAML file. With a [player profile](player-profiles.md) active, both kart and character must be supplied after merging defaults and run flags.

### `defaults`

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `defaults.track` | string | none (first local track) | Track asset ID (case-insensitive) or localized display name from your pack. |
| `defaults.kart` | string | none (first local kart) | Kart asset ID or localized display name. |
| `defaults.character` | string | none (first local character) | Character asset ID or localized display name. |
| `defaults.speed` | enum | omitted (modern `standard`, classic `l1`) | One of `standard`, `s0`, `s1`, `s2`, `s3`, `s4`, `s5`, `infinite`, `s8`, `rookie`, `beginner`, `l3`, `l2`, `l1`, `pro`; `auto` also selects from the pack. See [speed grades](#speed-grades). |
| `defaults.mode` | enum | `time-attack` | Supported: `time-attack`, `infinite-boost`. (`speed-solo`, `speed-team`, `item-solo`, `item-team`, RP, and item/bokbulbok modes are currently rejected as unimplemented.) See [race modes](#race-modes). |
| `defaults.ghost` | enum or path | `off` | `off`, `best` (local best ghost store), or a path ending in `.ksv` for explicit ghost playback. See [ghosts](#ghosts). |

`loadout.default` and `loadout.byKart` use the same fields as
[`--race-equipment`](../docs/gameplay/race-equipment.md). Per-race precedence is CLI
cosmetic flags, `--race-equipment` JSON, the selected profile, a matching `byKart` entry, then
`loadout.default`. Kart keys match the selected model ID case-insensitively. A
loadout `kartItemId` can choose the model when `--kart` is omitted; when
`--kart` is supplied, the item ID must refer to that model.

### `loadout`

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `loadout.default` | equipment object | empty | Baseline selection for any chosen kart. Fields and types are listed in the [equipment reference](../docs/gameplay/race-equipment.md). |
| `loadout.byKart` | model ID to equipment object map | empty | Per-model overrides. Supplied fields replace the same field from `loadout.default`; omitted fields keep the baseline. Model keys match case-insensitively, and duplicate keys that differ only by case are rejected. |

### `video`

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `video.width` | integer > 0 | `1280` | Desktop window width in pixels. |
| `video.height` | integer > 0 | `720` | Desktop window height in pixels. |
| `video.fullscreen` | boolean | `false` | Start the desktop window in fullscreen mode when `true`. |
| `video.antialiasing` | enum | `off` | `off`, `fxaa`, or `smaa` (native three-pass SMAA post-process). |
| `video.boost_blur` | boolean | `false` | Set to `true` to enable boost blur on supported karts in desktop play. This setting only controls the blur effect. |
| `video.adaptive_fov` | boolean | `false` | Enable adaptive field-of-view adjustment. |
| `video.z7_head_effect` | boolean | `true` | Show the authored Z7 kart head effect in desktop rendering. |
| `video.stress_mirror` | boolean | `true` | Show the rear-view mirror when another kart is behind you. Turning this off also skips its world rendering pass. |
| `video.display_filter` | enum | `off` | `off`, `crt`, or `crt-heavy`. CRT draws a vignette, four-pixel scanlines, and three-pixel RGB stripes over the composed desktop frame. The config parser does not accept `pixel`. |

Older files may use `window.width` and `window.height`. If `video` is absent,
those values are read into the current video settings. An explicit `video`
section takes precedence; missing dimensions keep the `1280` × `720` defaults.

### `audio`

Native desktop audio plays the track's authored background music and race
sound effects from the local pack. Track BGM is resolved from track metadata
(`bgmTheme`, `theme`, folder prefix, then `texTheme`) under
`sound_/bgm/<theme>` and `<theme>2`; one candidate is selected at race start
and retry. Race cues are resolved from `sound_/fx/kart`, `sound_/fx/etc`, and
`sound_/fx/road`. Output uses the default system audio device. `--headless` runs
and `--screenshot` captures never open an audio device, and a desktop run with
no available output device degrades silently instead of failing.

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `audio.bgm_enabled` | boolean | `true` | Loop the track's authored background music. |
| `audio.bgm_volume` | number, `0.0`–`1.0` | `1.0` | Background music volume. |
| `audio.fx_enabled` | boolean | `true` | Play countdown, engine, drift, boost, collision, reset, and lap/finish cues. |
| `audio.fx_volume` | number, `0.0`–`1.0` | `1.0` | Sound effect volume. |
| `audio.road_sound` | boolean | `false` | Play authored road-surface sounds; also requires `audio.fx_enabled` and non-zero `audio.fx_volume`. |

Values outside `0.0`–`1.0` (or non-finite values) are invalid. Setting a
channel's switch to `false` or its volume to `0.0` mutes that channel.

### `controls`

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `controls.active` | string | `default` | Name of the profile to use. Must match a key under `controls.profiles`. Overridden for one run by `--controls <PROFILE>`. |
| `controls.profiles` | mapping of profile name to action bindings | `default` profile | One or more named control profiles. |

Each profile binds these nine actions:

| Action | Meaning |
| --- | --- |
| `accelerate` | Throttle / accelerate |
| `brake` | Brake / reverse |
| `left` | Steer left |
| `right` | Steer right |
| `drift` | Drift / charge a mini-turbo |
| `boost` | Request boost |
| `reorder` | Reorder available boost slots |
| `instant` | Trigger an available instant boost / exceed charge |
| `reset` | Restart the current race |

Each action accepts either a single key string or a list of key strings:

```yaml
controls:
  active: default
  profiles:
    default:
      accelerate: [Up, O]               # current key plus legacy alternate
      brake: [Down, L]
      left: [Left, K]
      right: [Right, Semicolon]
      drift: [ShiftLeft, ShiftRight, W]
      boost: [ControlLeft, ControlRight, A]
      reorder: [AltRight, S]
      instant: [Space, X]
      reset: R
```

Older profiles may omit `reorder` and `instant`. The resolver fills missing
actions from the matching built-in profile while preserving explicitly set
keys. It drops a built-in alternate if an older profile already assigns that
key, then rejects any remaining duplicate bindings. The built-in `default`
profile includes the classic keyboard layout and alternate keys. The `wasd` profile remains available; its `instant`
action uses `X` because `Space` is its boost key, and slot reordering uses
`AltRight` because `S` is its brake key. `Escape` is reserved for
pause and prompt handling, and a key cannot be assigned to more than one
action in the same profile.

## Keyboard key reference

Key names follow the W3C UI Events `KeyboardEvent.code` naming, plus
case-insensitive short aliases for convenience. Matching is case-insensitive, so
`w`, `W`, `keyw`, and `KeyW` all refer to the same physical key.

| Intuitive alias | `KeyboardEvent.code` | Notes |
| --- | --- | --- |
| `A`–`Z` (for example `W`, `R`) | `KeyA`–`KeyZ` (for example `KeyW`, `KeyR`) | Letter keys by physical position; `W` is the alias for `KeyW`, `R` for `KeyR`. |
| `0`–`9` | `Digit0`–`Digit9` | Top-row digit keys. |
| `Up` | `ArrowUp` | Up arrow. |
| `Down` | `ArrowDown` | Down arrow. |
| `Left` | `ArrowLeft` | Left arrow. |
| `Right` | `ArrowRight` | Right arrow. |
| `Space` | `Space` | Space bar. |
| `Enter` | `Enter` | Enter / Return. |
| `Esc` | `Escape` | Reserved for pause and prompt handling; it cannot be bound to a driving action. |
| `Tab` | `Tab` | Tab key. |
| `LShift` | `ShiftLeft` | Left Shift. |
| `RShift` | `ShiftRight` | Right Shift. |
| `Shift` | binds both `ShiftLeft` and `ShiftRight` | Side-agnostic alias. |
| `LCtrl` | `ControlLeft` | Left Ctrl. |
| `RCtrl` | `ControlRight` | Right Ctrl. |
| `Ctrl` | binds both `ControlLeft` and `ControlRight` | Side-agnostic alias. |
| `LAlt` | `AltLeft` | Left Alt / Option. |
| `RAlt` | `AltRight` | Right Alt / Option. |
| `Alt` | binds both `AltLeft` and `AltRight` | Side-agnostic alias. |

The configuration is rejected if a key is assigned to more than one action in
the same profile. Use the canonical `KeyboardEvent.code` spellings when you
need to distinguish left from right modifiers (`ShiftLeft` versus
`ShiftRight`, and so on).

## Speed grades

For regular infinite boost on modern packs, use `--speed standard --mode infinite-boost`.
This keeps the standard boost duration. Reserve `--speed infinite` for extra-long boosts.

Every speed token is matched case-insensitively and can be set with
`defaults.speed` (persistent) or `--speed` (one run).

| Grade | Family / Pack | Guidance |
| --- | --- | --- |
| `standard` | modern (`cn`) | Balanced everyday preset (`speedType=7`). Recommended default for modern packs. |
| `s0`, `s1`, `s2`, `s3`, `s4`, `s5`, `infinite`, `s8` | modern (`cn`) | Complete modern speed channel set: `s0`–`s3` cover the core ascending ladder (`speedType=3,0,1,2`), `s4` (`4`) and `s5` (`5`) expose snapshot-only baselines, `infinite` (`6`) is a special grade for extra-long boosts, and `s8` (`8`) selects the S8 channel. |
| `rookie`, `beginner`, `l3`, `l2`, `l1`, `pro` | classic (`cn-retro` / `kr-retro`) | Six-step classic retro license ladder (`speedType=0..5`, ascending from `rookie` through `beginner`, `l3`, `l2`, `l1` to `pro`). Classic packs resolve on `kr-retro` for Korean packs and `cn-retro` otherwise. |
| omitted | auto | OpenKart chooses a suitable grade from the local pack automatically (`standard` for modern packs, `l1` / first classic grade for classic packs). |

The exact top speed, acceleration, and handling values combine clean-room speed
channel baselines with your local pack's tuning data. P872 selectors `1`–`4`
(`beginner`, `l3`, `l2`, `l1`) and P1141/P1616/P2626 S1–S3 time-attack stock
tables are embedded and applied when the local item identity matches. For P872,
an explicitly supplied `--p872-stock` row overrides the embedded row. If you
request a grade that is not available for the selected pack, OpenKart reports
the accepted tokens and exits non-zero. Because `--speed` overrides
`defaults.speed`, you can keep a favorite grade in the YAML file and switch for
a single race:

```sh
openkart run --speed s2
openkart run --speed rookie --mode time-attack
```

## Race modes

Set the mode with `defaults.mode` or `--mode <MODE>` (case-insensitive). The
default is `time-attack`.

| Mode | Status | Description |
| --- | --- | --- |
| `time-attack` | Supported | Solo timed run focused on lap and section times; no items. |
| `infinite-boost` | Supported | Solo boost-focused run (`driftMaxGauge=1`, preserving authored boost duration and tuning). |
| `speed-solo` | Rejected (unimplemented) | Parsed by config/CLI, but rejected at launch until solo race rivals/rules (and RP modes) are wired. |
| `speed-team` | Rejected (unimplemented) | Parsed by config/CLI, but rejected at launch until team speed rules are wired. |
| `item-solo` | Rejected (unimplemented) | Parsed by config/CLI, but rejected at launch until item/bokbulbok rules are wired. |
| `item-team` | Rejected (unimplemented) | Parsed by config/CLI, but rejected at launch until team item/bokbulbok rules are wired. |

## Ghosts

Ghost playback is wired into the native runtime:

| Value | Status | Meaning |
| --- | --- | --- |
| `off` | Supported | No ghost (built-in default). |
| `best` | Supported | Loads the local best for the pack layout, track, speed, lap count, and mode. A completed recording within the 600-second recording budget replaces the best only when it is faster. Saves live in `~/.openkart/ghosts/<pack-layout>/<track>/<speed>/<laps>/<mode>/best.ksv`. Set `OPENKART_GHOST_DIR` to override the store root. |
| `<PATH.ksv>` | Supported | Plays the recording as a translucent kart and minimap marker. Missing files, malformed replays, and competition mismatches report the file path. |

Legacy KSV files remain available through explicit playback. OpenKart checks
the track and speed whenever the replay carries those fields. The previous
three-part store path remains readable as an explicit file. Only files with
the full competition identity qualify for the current best store.

Ghost playback samples the recorded pose, transform, wheel steering/spin, and
animation state at the current race `elapsed_ms` each tick. `--ghost off`
disables any ghost value set in a config file for that run.

Use `--records off` to disable all local best reads and writes. This conflicts
with `--ghost best`. Desktop play defaults to `--records local` even with
`--ghost off`. Scripts and screenshots default to `off` and only read records
when explicitly given `local`. Set `--records-dir DIR` to override
`OPENKART_GHOST_DIR` for one race.

## Why laps are not in `config.yaml`

Lap counts are intentionally **not** part of the YAML schema. Every track asset
already contains its own authored race length, so OpenKart reads the lap count
from the track file at load time and falls back to `3` only when the track does
not provide one. Keeping laps out of `config.yaml` means your config stays
portable: switching tracks never forces you to edit the config, and a track's
authored length is respected by default.

For a one-off custom race length, use the CLI-only override:

```sh
openkart run --laps 5
```

`--laps` accepts an integer of `1` or more. Because it is not a YAML key, do
not add `defaults.laps` or a top-level `laps` entry to new config files; use
`--laps` instead.

## Copy-pasteable templates

Save any of these as `~/.openkart/config.yaml` (or pass it with `--config`).
Replace `/path/to/Data` and the asset selectors with values from
`openkart list`.

### Arrow-key setup

```yaml
# ~/.openkart/config.yaml — arrow keys, Shift drift, Ctrl boost, R reset
client: /path/to/Data

defaults:
  track: your_track_id
  kart: your_kart_id
  character: your_character_id
  speed: standard
  mode: time-attack
  ghost: off

video:
  width: 1280
  height: 720
  fullscreen: false
  antialiasing: off
  boost_blur: false
  adaptive_fov: false

audio:
  bgm_enabled: true
  bgm_volume: 1.0
  fx_enabled: true
  fx_volume: 1.0
  road_sound: false

controls:
  active: arrows
  profiles:
    arrows:
      accelerate: Up
      brake: Down
      left: Left
      right: Right
      drift: [ShiftLeft, ShiftRight]
      boost: [ControlLeft, ControlRight]
      reset: R
```

### WASD setup

```yaml
# ~/.openkart/config.yaml — W/A/S/D driving, Space boost, Shift drift
client: /path/to/Data

defaults:
  track: your_track_id
  kart: your_kart_id
  character: your_character_id
  speed: standard
  mode: time-attack
  ghost: off

video:
  width: 1280
  height: 720
  fullscreen: false
  antialiasing: off
  boost_blur: false
  adaptive_fov: false

audio:
  bgm_enabled: true
  bgm_volume: 1.0
  fx_enabled: true
  fx_volume: 1.0
  road_sound: false

controls:
  active: wasd
  profiles:
    wasd:
      accelerate: W
      brake: S
      left: A
      right: D
      drift: Shift
      boost: Space
      reset: R
```

### Multi-profile setup

Keep as many named profiles as you like under `controls.profiles` and switch
the persistent choice with `controls.active`, or switch for one run with
`--controls <PROFILE>`:

```yaml
# ~/.openkart/config.yaml — three profiles, WASD active by default
client: /path/to/Data

defaults:
  track: your_track_id
  kart: your_kart_id
  character: your_character_id
  speed: standard
  mode: time-attack
  ghost: off

video:
  width: 1280
  height: 720
  fullscreen: false
  antialiasing: off
  boost_blur: false
  adaptive_fov: false

audio:
  bgm_enabled: true
  bgm_volume: 1.0
  fx_enabled: true
  fx_volume: 1.0
  road_sound: false

controls:
  active: wasd
  profiles:
    arrows:
      accelerate: Up
      brake: Down
      left: Left
      right: Right
      drift: Shift
      boost: Ctrl
      reset: R
    wasd:
      accelerate: W
      brake: S
      left: A
      right: D
      drift: Shift
      boost: Space
      reset: R
    left_handed:
      accelerate: I
      brake: K
      left: J
      right: L
      drift: [LShift, RShift]
      boost: Space
      reset: O
```

```sh
# Use the arrow profile for one race without editing the file
openkart run --controls arrows

# Use the left-handed profile and save it as the persistent active profile
# (edit controls.active in the YAML file)
openkart run --controls left_handed
```

## Validation and troubleshooting

- Config errors include the config file path so you can find the bad line
  quickly. Run `openkart config show` to print the effective config path and
  resolved values.
- `video.width` and `video.height` must be greater than zero.
- `audio.bgm_volume` and `audio.fx_volume` must be finite numbers between `0.0` and `1.0`; `false` switches and `0.0` volumes are valid mute settings.
- `video.antialiasing` must be `off`, `fxaa`, or `smaa`.
- `defaults.speed`, `defaults.mode`, and `--controls` must name a supported
  value or profile; invalid values produce a non-zero exit and an explanatory
  message.
- `--ticks` requires `--headless`; `--screenshot` conflicts with `--headless`.
- Malformed YAML (wrong indentation, unclosed list, tabs) is rejected with the
  file path and parser location.
- If a selector matches no local asset, see
  [Troubleshooting missing assets](getting-started.md#6-troubleshooting-missing-assets).

For every flag and exit code, see the [CLI reference](../docs/cli/reference.md).
