# `fathomdb-engine` Integration Tests

Integration tests in this directory use two layouts to balance fast Cargo
linking (`90` engine binaries: `75` standalone + `15` grouped crates, instead
of `323+`) against process-level isolation:

## Where to put a new integration test

1. **Default — grouped crate (`tests/<group>/main.rs`):** Add new pure engine
   integration tests as a module inside the matching `tests/<group>/` crate
   (e.g. `default_core`, `default_slices`, `test_hooks_core`,
   `test_hooks_projections`, `test_hooks_search_eval`, `op_hooks_suite`,
   `migration_hooks_suite`, `slice30_d_suite`). Grouping avoids compiling and
   linking a separate binary for every file.
2. **Exception — standalone binary (`tests/<name>.rs`):** Create a top-level
   `tests/<name>.rs` file **only** if the test mutates or asserts on
   process-global state, is externally path-pinned by a harness/workflow, or
   requires its own OS process boundary:
   - Mutating environment variables (`std::env::set_var`, `std::env::remove_var`)
   - Calling `configure_runtime(...)` (process-wide runtime singleton —
     including tests that open a raw `rusqlite::Connection::open(...)` before
     `Engine::open(...)` or mix raw-SQL tests with `Engine::open` tests under
     single-process `--serial` execution)
   - Mutating process working directory (`std::env::set_current_dir`)
   - Asserting process-wide OS/test counters or shared buffers that would race
     sibling modules under default parallel `cargo test --test <group>`
     (`/proc/self/fd`, `/proc/self/task`, `VmRSS`/`VmHWM`,
     `clock_reads_for_test()`, `take_slice71_search_statement_trace_for_test()`)
   - Unfiltered `current_exe()` self-spawning, subreaper/GDB/FUSE hooks, or
     close-reopen `flock` isolation across sibling spawns

`scripts/check-test-target-coverage.py` statically checks all grouped crates
under `tests/*/` (excluding `tests/support/` and `tests/fixtures/`) and fails
if a grouped module calls `set_var`, `remove_var`, `configure_runtime`, or
`set_current_dir`.

## Running a single test

```bash
# Standalone binary (tests/foo.rs):
cargo test -p fathomdb-engine --test foo

# Grouped module (tests/<group>/<module>.rs):
cargo test -p fathomdb-engine --test <group> <module>::

# Specific test function inside a grouped module:
cargo test -p fathomdb-engine --test default_core <module>::<test_fn> -- --exact
```
