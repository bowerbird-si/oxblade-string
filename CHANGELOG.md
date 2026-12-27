# Changelog

All notable changes to this package. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow the package standards'
versioning rules: while the version is `0.x`, a minor release may break, a patch never does.

## [Unreleased]

## [0.6.0] - 2026-12-27

Requires `oxblade` 0.9 (was 0.8) and `laravel-rust` 0.7 (was 0.5).

### Changed

- **Breaking:** requires `oxblade` 0.9 (was 0.8) and `laravel-rust` 0.7 (was 0.5).

### Migration from 0.5
Update your dependencies in `Cargo.toml`.
Before:

```toml
[dependencies]
oxblade = "0.8"
laravel-rust = "0.5"
oxblade-string = "0.5"
```

After:

```toml
[dependencies]
oxblade = "0.9"
laravel-rust = "0.7"
oxblade-string = "0.6"
```

## [0.5.0] - 2026-12-23

Requires `oxblade` 0.8 (was 0.7) and `laravel-rust` 0.5 (was 0.4).

### Changed

- **Breaking:** requires `oxblade` 0.8 (was 0.7) and `laravel-rust` 0.5 (was 0.4).

### Added

- A Discord community badge, a "Questions and help" contact in the issue chooser and `SUPPORT.md`.
- `LICENSES/MIT.txt`. From kit `v0.3.24` on, `oss-check` requires the MIT licence text when `NOTICE` states
  the MIT licence outside the upstream's section, as it does for the second PHP package this port
  translates. The crate's `include` list is unchanged, so the file is not packaged.

### Fixed

- The install commands and requirement lines in the README and the guides name the current versions.

### Migration from 0.4

Update your dependencies in `Cargo.toml`.

Before:

```toml
[dependencies]
oxblade = "0.7"
laravel-rust = "0.4"
oxblade-string = "0.4"
```

After:

```toml
[dependencies]
oxblade = "0.8"
laravel-rust = "0.5"
oxblade-string = "0.5"
```

## [0.4.0] - 2026-12-17

Requires `oxblade` 0.7 (was 0.6) and `laravel-rust` 0.4 (was 0.3).

### Changed

- **Breaking:** requires `oxblade` 0.7 (was 0.6) and `laravel-rust` 0.4 (was 0.3).

### Migration from 0.3

Update your dependencies in `Cargo.toml`.

Before:

```toml
[dependencies]
oxblade = "0.6"
laravel-rust = "0.3"
oxblade-string = "0.3"
```

After:

```toml
[dependencies]
oxblade = "0.7"
laravel-rust = "0.4"
oxblade-string = "0.4"
```


## [0.3.1] - 2026-12-14

### Changed

- Use `oxblade::engine::RequestContext::clone_host_state()` (Matches `bowerbird-si/oxblade#194`)
  when compacting request facts for `render_with_request`, preserving host state and context
  attachments without cloning caller map backing tables.
- Require `oxblade` `>= 0.6.5`.

## [0.3.0] - 2026-12-14

Supports `oxblade` 0.6 and `laravel-rust` 0.3 with the optional `laravel` feature.

### Added

- `RestrictedBlade` reuses up to eight admitted programs by exact source and its fixed
  compile policy. It evicts the least recently used entry without active callers, and checks
  the supplied data on every render.
- `Limits::with_request_bytes` and `Limits::with_included_view_bytes` configure independent
  caps. Both default to 256 KiB. Nested views share the existing 1 MiB output budget.

### Changed

- **Breaking:** `render_with_request` rejects oversized request facts and facts nested over 64
  levels. Pass plain values or borrowed JSON in place of application engine objects.
- **Breaking:** Includes, layouts and anonymous components with oversized view source return
  `ErrorKind::Limit(LimitKind::IncludedViewBytes)` before parsing.
- Updated the package kit to 0.3.21.

### Migration from 0.2

In `Cargo.toml`, update `oxblade-string = "0.2"` to `oxblade-string = "0.3"`.
Existing engine setup uses the new defaults:

```rust
let blade = StringBlade::builder(loader).build()?;
```

If your application intentionally passes larger requests or views, set the byte caps when
building the engine:

```rust
let limits = Limits::default()
    .with_request_bytes(512 * 1024)?
    .with_included_view_bytes(512 * 1024)?;
let blade = StringBlade::builder(loader).limits(limits).build()?;
```

Rendering in-memory sources through Laravel's application engine awaits upstream
`laravel-rust` support. The provider registers `StringBlade` for in-memory rendering.

## [0.2.1] - 2026-12-12

### Fixed

- Reuse compiled string templates only when the root file ID and compile settings match. Forward the application loader's lookup metadata.
- Stream PHP-compatible database cache keys and bound missing-field diagnostics at a UTF-8 boundary.
- Render unsigned 64-bit integers exactly in StringBlade with oxblade 0.6.1. RestrictedBlade keeps the restricted policy's number range.
- Check wide JSON data with an iterator stack that grows with nesting depth.

### Added

- Add `StringBladeServiceProvider::with_restricted()` so registering a shared `RestrictedBlade` is opt-in and the default provider leaves existing application bindings untouched.
- Expand PHP conformance, compile the Laravel guide examples, and strengthen the cache, restricted-language and fuzz checks.

## [0.2.0] - 2026-12-11

Requires `oxblade` 0.6 and `laravel-rust` 0.3 (was `oxblade` 0.5 and `laravel-rust` 0.2).

### Changed

- **Breaking:** requires `oxblade` 0.6 (was 0.5.2) and `laravel-rust` 0.3 (was 0.2, feature `laravel`).

### Migration from 0.1

Update `oxblade`, `oxblade-string`, and (with the `laravel` feature) `laravel-rust` together. No
changes are needed to `StringBlade`, `RestrictedBlade`, `StringBladeServiceProvider`, or templates.

Before:

```toml
[dependencies]
oxblade = "0.5"
oxblade-string = "0.1"
```

After:

```toml
[dependencies]
oxblade = "0.6"
oxblade-string = "0.2"
```

With the `laravel` feature, bump `laravel-rust` to `"0.3"` and `oxblade-string` to
`{ version = "0.2", features = ["laravel"] }`.

## [0.1.1] - 2026-12-10

### Fixed

- The manifest keeps five keywords, the most crates.io accepts. This is the first version on
  crates.io. 0.1.0 was tagged as `v0.1.0` but never published, because its manifest had seven
  keywords.

## [0.1.0] - 2026-12-10

Tagged as `v0.1.0`, never published to crates.io: its manifest had too many keywords. The
first version on crates.io is 0.1.1.

### Added

- First release: a Rust port of `wpb/string-blade-compiler` 6.0.3 and of
  `flynsarmy/db-blade-compiler` v9.0.2, on the oxblade 0.5 engine.
- `StringBlade`: one engine that renders Blade templates held in strings (`render_str`,
  `render`, `render_with_markup`, `render_with_request`) and in model fields (`render_db`,
  `render_db_field`), with a bounded cache of compiled templates and PHP's cache keys and
  reuse rules. `compiles()` says how many templates it compiled.
- `StringTemplate`, `DbOptions` and `DbTemplate`: the cache key, reuse time and reference key
  of a template, and the database package's settings.
- `RestrictedBlade`: an engine for templates from authors you do not trust, under oxblade's
  restricted policy. A template there is a small, fixed language over the data it is given:
  no code, raw echo, include or call.
- `Limits`: template size, data size, collection size, depth of nested views, output, loop
  iterations and evaluation work. Data depth is fixed at 64 levels.
- The `laravel` feature: `StringBladeServiceProvider`, `StringBladeConfig` and the
  `STRING_BLADE_CACHE_TIMEOUT` environment setting.
- 157 PHP fixtures generated by the two packages, and four fuzz targets.

### Differences from PHP

The README's "Differences from PHP" and `parity.toml` list every one. The main ones:

- An edited template is seen at once under a reused cache key. PHP keeps rendering the old
  template until its reuse time ends.
- A raw echo prints a field declared with `render_with_markup` and is a render error on plain
  data, except null, which prints nothing. PHP prints any string raw.
- A missing model field is an error. PHP renders an empty string.
- PHP blocks are compile errors; oxblade has no PHP.
- Limits on every render. PHP has none.
- An integer in the data above the signed 64-bit range is refused, because oxblade would print
  it through a float and change its last digits.
