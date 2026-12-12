# Fuzz targets

`cargo-fuzz` targets for the crate's two engines, its limits and its key derivation, each with
a small committed corpus under `corpus/<target>/`. An input is a template, a newline, and the
data as JSON.

| Target | Input | Invariants |
| --- | --- | --- |
| `render` | Template and JSON on `StringBlade` | The sink-free render escapes the canary, each known sink has its own output assertion, and successful renders stay within the output limit. |
| `restricted` | Template and JSON on `RestrictedBlade` | Escapes the canary and stays within the 256 KiB output budget of restricted policy v1. |
| `limits` | Deep and wide data, loops, long chains and padded templates | Each case hits its stated size or render limit or produces the expected result. |
| `cache_keys` | Table, field, id and template | Arbitrary inputs give deterministic lowercase hex keys. Fixed cases match the PHP oracle. |

## Run

A nightly toolchain and `cargo-fuzz` are needed:

```shell
rustup toolchain install nightly
cargo install cargo-fuzz
cd fuzz
cargo +nightly fuzz build
cargo +nightly fuzz run render corpus/render -- -max_total_time=90
cargo +nightly fuzz run restricted corpus/restricted -- -max_total_time=90
cargo +nightly fuzz run limits corpus/limits -- -max_total_time=90
cargo +nightly fuzz run cache_keys corpus/cache_keys -- -max_total_time=90
```

libFuzzer writes the inputs a run discovers into the same directory as the seeds, so the
committed seeds stay small. Discard what a run leaves behind with `git restore fuzz/corpus`,
or keep an input that reproduces a bug as a seed. A failing input is written to
`fuzz/artifacts/<target>/`; reproduce it with:

```shell
cargo +nightly fuzz run <target> artifacts/<target>/<file>
```

## Last run

2026-12-10, nightly-2026-11-15, oxblade 0.5.2, 90 seconds each: no crash, no timeout, no
failed invariant.

| Target | Runs |
| --- | --- |
| `render` | 358 531 |
| `restricted` | 740 437 |
| `limits` | 910 |
| `cache_keys` | 2 436 321 |

The `limits` target states each case's outcome. Its first run failed on one of its own
expectations, which had not counted the copies a concatenation makes as work; the target now
does.
