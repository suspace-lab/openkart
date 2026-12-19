# Local P872 race tuning

OpenKart reads your installed P872 `Data` directory for models, tracks,
catalog identities, and `BodyParam`. For P872 `beginner`, `l3`, `l2`, and
`l1`, also pass a local stock JSON file you have the right to use when you
want the corresponding exact stock overrides. The `Data` directory supplies
the base parameters. The additional JSON supplies the 25 per-model values
for each speed. OpenKart reads the normalized JSON directly.

```sh
openkart run --client /path/to/Data --track YOUR_TRACK --kart YOUR_KART \
  --character YOUR_CHARACTER --speed l1 --p872-stock /path/to/authorized-stock.json
openkart run --client /path/to/Data --speed l1 --headless --ticks 300
```

Both desktop and headless use the same parameter path. A matching local row
overrides the corresponding compiled fields before the physics mapping and
per-race equipment are applied. With the appropriate source values this
preserves the original stock profile. The app validates the schema and
vehicle identity. The supplied values and permission to use them come from
you or your data provider.

For a race without a matching row, use the default client-based behavior.
OpenKart uses the local `BodyParam` and shared speed baseline, which can
differ from exact stock calibration. It prints a warning on stderr and emits
`"physics_source":"p872_client_baseline"` in JSON. `--ghost best` is disabled
for that run, an explicit ghost path returns an error, and no best record is
loaded or saved. A matching row reports `"physics_source":"p872_local_stock"`.
Best records from local stock are grouped by region and the SHA-256 of the
input JSON. Editing the JSON, including its formatting, creates a separate
record namespace. The four affected P872 speed grades take this path in
both time attack and infinite boost.

## JSON format

The object contains `fields` (25 unique field names) and `vehicles` (one or
more entries). Each entry has the form
`[kartItemId, "internalModelName", [beginnerValues, l3Values, l2Values, l1Values]]`.
The item ID must match the selected model in your pack's item table, with
case-insensitive model matching. Each speed array contains 25 finite
numbers in the order given in `fields`. The loader converts each number to
float32. The file size limit is 4 MiB, and a malformed or unreadable file
produces a command error.

These are the accepted field names in a conventional order.

```text
mass airFriction dragFactor forwardAccel backwardAccel gripBrake slipBrake
maxSteerDeg steerConstraint frontGripFactor rearGripFactor driftTrigFactor
driftTrigTime driftSlipFactor driftEscapeForce cornerDrawFactor driftLeanFactor
steerLeanFactor driftMaxGauge normalBoosterTime teamBoosterTime transAccelFactor
boostAccelFactor startBoosterTimeSpeed startForwardAccelSpeed
```
