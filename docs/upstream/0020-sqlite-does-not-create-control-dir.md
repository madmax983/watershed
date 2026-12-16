# Upstream issue draft: SQLite does not create the control database directory

Target: Autumn 0.12.0 (`autumn-web`). Watershed finding F-38 (Bug).

## What happens

Boot fails with "unable to open database file" when the directory of the
control database does not exist. The error does not name the path.

## How to see it

Watershed makes the directory itself
(`crates/watershed-confluence/src/plan.rs:117`). Test:
`crates/watershed-confluence/tests/plan.rs`,
`a_station_has_two_fleets_replicated_to_the_run_dir`.

## Expected

Boot creates the directory, or the error names the missing path.
