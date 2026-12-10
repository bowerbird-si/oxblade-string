# oxblade-string

Rust port of [`wpb/string-blade-compiler`](https://github.com/TerrePorter/StringBladeCompiler): this crate renders Blade templates held in strings, and in model fields as [`flynsarmy/db-blade-compiler`](https://github.com/Flynsarmy/laravel-db-blade-compiler) does, with the oxblade engine.

It has two engines. `StringBlade` renders templates you trust, with what the PHP packages give.
`RestrictedBlade` renders templates from authors you do not trust, as a small, fixed language
over the data they are given.

| If you want to… | Read |
| --- | --- |
| Render a first template from a string or a model field | [Getting started](getting-started.md) |
| Render a mail, a page body or a template a user wrote | [Cookbook](cookbook.md) |
| Decide which engine a template needs, and set the limits | [Security](security.md) |
| Understand cache keys, reuse times and invalidation | [Caching](caching.md) |
| Render a template stored in a model field | [Database templates](database-views.md) |
| Use the crate in a Laravel for Rust application | [Laravel](laravel.md) |
| Find the Rust equivalent of a PHP call | [Migrating from PHP](migrating-from-php.md) |
| Understand an error message | [Troubleshooting](troubleshooting.md) |

Community package, not affiliated with Laravel.
