# 3. One cache entry per key, reused only for the same content

2026-12-06.

## Context

PHP's string compiler keeps one compiled file per `cache_key` and never compares content: a
reused key with a changed template renders the old template until its TTL ends. Its compiled
files live on disk forever. The database compiler rewrites its file on every render and never
calls `isExpired()` while rendering.

## Decision

- The cache holds one entry per cache key, as PHP keeps one file. An entry is reused only when
  the SHA-256 of the template equals the entry's digest.
- The age rules are PHP's: forced, no entry, a TTL of zero, or `now >= compiled + ttl`; for a
  model, the cache switch, then `updated_at >= compiled`. The clock is injectable.
- The cache is bounded: 256 entries and 8 MiB of template source, least recently used first.
- Keys use PHP's recipes (`md5`, and `md5('db_' . table . '_' . field . '_' . id)`) so they can
  be compared with the oracle. MD5 is only a key here.

## Consequences

- An edited template is seen at once under any key. This differs from PHP and is listed under
  differences.
- Memory does not grow with the number of templates an application ever rendered.
- `isExpired` is not a public method: the engine applies the rule itself, and tests compare each
  decision with the oracle's.
