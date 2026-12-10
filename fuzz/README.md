# Fuzz targets

`cargo-fuzz` targets for the crate's two engines, its limits and its key derivation, each with
a small committed corpus under `corpus/<target>/`. An input is a template, a newline, and the
data as JSON.

| Target | Input | Invariants |
| --- | --- | --- |
| `render` | A template and JSON data, on `StringBlade` under the default limits | No panic. A successful render returns no more than the output limit. A template that spells none of the markup sinks (`{!!`, `@lang`, `@choice`, `@json`, `@js`) never prints a data value as markup: a canary in the data must not appear in the output. |
| `restricted` | A template and JSON data, on `RestrictedBlade` | No panic. A successful render has every value of the data HTML-escaped: the canary must not appear in it. The output stays below a runaway size. |
| `limits` | Templates built by nesting, repetition, loops and long chains; data nested deeply or padded, under small time budgets | Each case has the outcome it must give: a template over the size limit is `TemplateBytes`, oversized data is `DataBytes`, deep data is `DataDepth`, a loop that cannot finish is an engine limit, data that is not an object is `InvalidData`. |
| `cache_keys` | A table, field, id and template | A key is 32 hex characters that follow PHP's recipe, or the key given. The same input gives the same key. |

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
| `render` | 363 772 |
| `restricted` | 540 216 |
| `limits` | 854 |
| `cache_keys` | 2 131 903 |

The `limits` target states each case's outcome. Its first run failed on one of its own
expectations, which had not counted the copies a concatenation makes as work; the target now
does.
