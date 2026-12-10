# oxblade-string

Render Blade templates from strings and database model fields in oxblade, with `RestrictedBlade` for untrusted templates.

Rust port of [`wpb/string-blade-compiler`](https://github.com/TerrePorter/StringBladeCompiler) and [`flynsarmy/db-blade-compiler`](https://github.com/Flynsarmy/laravel-db-blade-compiler). It has two engines: `StringBlade` renders templates you trust, and `RestrictedBlade` renders templates from untrusted authors as a small, fixed language over the data they receive.

## Start

| If you want to… | Read |
| --- | --- |
| Install the crate and render a first template from a string or model field | [Getting started](getting-started.md) |
| Register `StringBladeServiceProvider` and configure `StringBladeConfig` | [Laravel](laravel.md) |

## Guides

| If you want to… | Read |
| --- | --- |
| Render templates stored in database columns via `DbTemplate` | [Database templates](database-views.md) |
| Understand in-memory cache keys, reuse times and invalidation | [Caching](caching.md) |
| Choose between `StringBlade` and `RestrictedBlade`, and configure limits | [Security](security.md) |

## Cookbook

| If you want to… | Read |
| --- | --- |
| Render a welcome mail, a model page body or an untrusted template | [Cookbook](cookbook.md) |

## Reference

| If you want to… | Read |
| --- | --- |
| Diagnose compile errors, raw-echo rejections, limits and restricted checks | [Troubleshooting](troubleshooting.md) |

## Migrating

| If you want to… | Read |
| --- | --- |
| Map `wpb/string-blade-compiler` and `flynsarmy/db-blade-compiler` to Rust | [Migrating from PHP](migrating-from-php.md) |

Community package, not affiliated with Laravel.
