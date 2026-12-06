# oxblade-string

Rust port of [`wpb/string-blade-compiler`](https://github.com/TerrePorter/StringBladeCompiler): this crate renders Blade templates held in strings, and in model fields as [`flynsarmy/db-blade-compiler`](https://github.com/Flynsarmy/laravel-db-blade-compiler) does, with the oxblade engine.

**A template is code.** Render only templates you trust. Content written by untrusted authors
is not supported by this release. The [security page](security.md) says what that means.

| If you want to… | Read |
| --- | --- |
| Render a first template from a string or a model field | [Getting started](getting-started.md) |
| Decide which templates you may render, and set the limits | [Security](security.md) |
| Understand cache keys, reuse times and invalidation | [Caching](caching.md) |
| Render a template stored in a model field | [Database templates](database-views.md) |
| Use the crate in a Laravel for Rust application | [Laravel](laravel.md) |
| Find the Rust equivalent of a PHP call | [Migrating from PHP](migrating-from-php.md) |

Community package, not affiliated with Laravel.
