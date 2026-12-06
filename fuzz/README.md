# Fuzz targets

`cargo-fuzz` targets for the crate's limits and key derivation, each with a small committed
corpus under `corpus/<target>/`.

| Target | Input | Invariants |
| --- | --- | --- |
| `render` | A template and JSON data, under the default limits | No panic. A successful render returns no more than the output limit. A failure is one of the crate's errors. |
| `limits` | Templates built by nesting, repetition, loops and long chains; data nested deeply or padded, under small time budgets | No panic and no hang. A template over the size limit is `TemplateBytes`. Oversized data is `DataBytes`. |
| `cache_keys` | A table, field, id and template | A key is 32 hex characters, or the key given. The same input gives the same key. |

## Run

A nightly toolchain and `cargo-fuzz` are needed:

```sh
rustup toolchain install nightly
cargo install cargo-fuzz
cd fuzz
cargo +nightly fuzz build
cargo +nightly fuzz run render corpus/render -- -max_total_time=90
cargo +nightly fuzz run limits corpus/limits -- -max_total_time=90
cargo +nightly fuzz run cache_keys corpus/cache_keys -- -max_total_time=90
```

libFuzzer writes the inputs a run discovers into the same directory as the seeds, so the
committed seeds stay small. Discard what a run leaves behind with `git restore fuzz/corpus`,
or keep an input that reproduces a bug as a seed. A failing input is written to
`fuzz/artifacts/<target>/`; reproduce it with:

```sh
cargo +nightly fuzz run <target> artifacts/<target>/<file>
```

## Last run

2026-12-06, nightly-2026-11-15, in a release build with sanitizers:

| Target | Runs | Time | Result |
| --- | --- | --- | --- |
| `render` | 200 390 | 90 seconds | No crash, no timeout, no failed invariant. |
| `limits` | 287 | 120 seconds | No crash, no timeout, no failed invariant. |
| `cache_keys` | 1 482 335 | 90 seconds | No crash. |

The first `limits` run, with every case under the default budgets, hit libFuzzer's 15 second
timeout on one input. The target now uses small time budgets for the loop-heavy cases; the
`render` target covers the defaults.
