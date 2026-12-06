# Conformance

The PHP oracle runs the released string and database Blade compilers against Laravel 13.45.0.
The fixtures describe PHP's behavior even where the Rust port will intentionally differ.

| Path | Contents |
| --- | --- |
| `cases/blade.json` | Blade syntax and rendering errors |
| `cases/string.json` | String views, the string compiler and its cache |
| `cases/db.json` | Model fields, the database compiler and its cache |
| `php/` | Locked Composer project and PHP runner |
| `fixtures/` | Generated results and provenance, keyed by case ID |

Each case provides PHP and Rust template sources and a data object. Where a view needs different
syntax, `rust_views` overrides the entries in `views` by name. A null Rust source with
`"port": "untested"` marks a PHP-only case. A null PHP source exercises the explicit null template
option. The fixture records either `out` or `error` and any requested facts, such as a cache key,
view name, compiled filename or expiry observation. A scenario that renders twice records the
first output as `first` and the second as `out`. The fixture count is the total number of case IDs
across the three groups.

## Install and boot

Composer installs `flynsarmy/db-blade-compiler` v9.0.2 normally. A canonical Composer package
repository pins `wpb/string-blade-compiler` 6.0.3 to its original source archive at
`89fa88cd782c05d4eabd7b18273a14f6490fba09`. Its original Laravel 6–8 constraint cannot resolve beside
Laravel 13, so the repository metadata keeps its PHP constraint and omits the framework constraint.
No upstream source files are patched. The lock records the versions and references.

Each case uses a fresh Laravel CLI process rooted at `php/`. The runner creates a private bootstrap
cache, view directory and compiled directory under the system temp directory. It bootstraps Laravel
before registering the string provider, then resolves the view factory and the string engine. The
provider binds the string compiler only when Laravel resolves the engine resolver. Booting with
directive autoload switched on, or resolving the factory too early, can break that sequence. The
corresponding cases exercise those failures explicitly.

The database package writes to `php/storage/app/db-blade-compiler/views`, which must already exist.
The runner creates the directory before running cases, deletes the compiled file for each case and
removes the directories it created. Carbon's time is frozen. The database expiry cases set file
times relative to that instant. The string compiler calls native `time()`, so its expiry cases set
file times well on either side of the actual TTL boundary.

## Regenerate

Run both commands from the repository root. The kit uses the image digest in `parity.toml`.

```sh
scripts/kit parity regenerate
scripts/kit parity check
```

Commit the generated fixture files with the cases that changed. Never edit a fixture by hand or
commit output generated with a different PHP environment. The check regenerates and compares the
fixtures byte for byte.
