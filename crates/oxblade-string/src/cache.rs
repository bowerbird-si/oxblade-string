//! The compiled-template cache and the rules for reusing a compiled template.

use std::{
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering as AtomicOrdering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use oxblade::compile::Program;
use sha2::{Digest as _, Sha256};

use crate::error::Error;

/// The time, for the cache's age rules.
///
/// Pass a clock of your own to test expiry without waiting. The rules compare whole
/// seconds, as PHP compares `time()` with a file's modification time.
pub trait Clock: Send + Sync + 'static {
    /// The seconds since the Unix epoch.
    fn now(&self) -> u64;
}

/// The system clock.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_secs())
    }
}

/// A clock that moves only when the test moves it.
///
/// ```
/// use std::sync::Arc;
/// use oxblade_string::{Clock, StepClock};
///
/// let clock = Arc::new(StepClock::at(1_700_000_000));
/// assert_eq!(clock.now(), 1_700_000_000);
/// clock.advance(300);
/// assert_eq!(clock.now(), 1_700_000_300);
/// ```
#[derive(Debug, Default)]
pub struct StepClock(AtomicU64);

impl StepClock {
    /// A clock at a given time, in seconds since the Unix epoch.
    #[must_use]
    pub fn at(seconds: u64) -> Self {
        Self(AtomicU64::new(seconds))
    }

    /// Moves the clock forward.
    pub fn advance(&self, seconds: u64) {
        self.0.fetch_add(seconds, AtomicOrdering::SeqCst);
    }
}

impl Clock for StepClock {
    fn now(&self) -> u64 {
        self.0.load(AtomicOrdering::SeqCst)
    }
}

/// The size of the compiled-template cache and the default reuse time.
///
/// PHP keeps one compiled file per cache key, for as long as the file lasts. Here compiled
/// templates are held in memory, least recently used first.
///
/// ```
/// use std::time::Duration;
/// use oxblade_string::CacheOptions;
///
/// let options = CacheOptions::default().with_max_entries(16).unwrap();
/// assert_eq!(options.max_entries(), 16);
/// assert_eq!(options.default_expires(), Duration::from_secs(300));
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct CacheOptions {
    max_entries: usize,
    max_bytes: usize,
    default_expires: Duration,
}

impl Default for CacheOptions {
    fn default() -> Self {
        Self {
            max_entries: 256,
            max_bytes: 8 * 1024 * 1024,
            default_expires: Duration::from_secs(300),
        }
    }
}

impl CacheOptions {
    /// The most compiled templates kept. Default: 256.
    #[must_use]
    pub const fn max_entries(&self) -> usize {
        self.max_entries
    }

    /// The most template source kept, in bytes. Default: 8 MiB.
    #[must_use]
    pub const fn max_bytes(&self) -> usize {
        self.max_bytes
    }

    /// How long a template is reused when it gives no time of its own. Default: 300 seconds,
    /// the default of PHP's `blade.secondsTemplateCacheExpires`.
    #[must_use]
    pub const fn default_expires(&self) -> Duration {
        self.default_expires
    }

    /// Sets the most compiled templates kept. Zero is refused.
    pub fn with_max_entries(self, count: usize) -> Result<Self, Error> {
        if count == 0 {
            return Err(Error::config("the cache entry limit cannot be zero"));
        }
        Ok(Self {
            max_entries: count,
            ..self
        })
    }

    /// Sets the most template source kept. Zero is refused.
    pub fn with_max_bytes(self, bytes: usize) -> Result<Self, Error> {
        if bytes == 0 {
            return Err(Error::config("the cache size limit cannot be zero"));
        }
        Ok(Self {
            max_bytes: bytes,
            ..self
        })
    }

    /// Sets the default reuse time. Zero recompiles every template on every render.
    #[must_use]
    pub fn with_default_expires(self, ttl: Duration) -> Self {
        Self {
            default_expires: ttl,
            ..self
        }
    }
}

/// The SHA-256 of a template source. A key is reused only for the same content.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Digest([u8; 32]);

impl Digest {
    pub(crate) fn of(source: &str) -> Self {
        Self(Sha256::digest(source.as_bytes()).into())
    }
}

pub(crate) struct Entry {
    digest: Digest,
    source_len: usize,
    program: Arc<Program>,
    compiled_at: u64,
}

/// The compiled time of an entry that holds the template's content, or of any entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Found {
    /// The key holds the same content.
    Same(u64),
    /// The key holds other content.
    Other,
    /// The key has no entry.
    Missing,
}

/// Compiled templates, one per cache key, least recently used first.
pub(crate) struct Cache {
    entries: Mutex<Vec<(String, Entry)>>,
    options: CacheOptions,
}

impl Cache {
    pub(crate) fn new(options: CacheOptions) -> Self {
        Self {
            entries: Mutex::new(Vec::new()),
            options,
        }
    }

    pub(crate) fn options(&self) -> &CacheOptions {
        &self.options
    }

    /// Looks a key up, marks it as recently used, and reports what it holds.
    pub(crate) fn find(&self, key: &str, digest: Digest) -> Found {
        let mut entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(index) = entries.iter().position(|(name, _)| name == key) else {
            return Found::Missing;
        };
        let (_, entry) = entries.remove(index);
        let found = if entry.digest == digest {
            Found::Same(entry.compiled_at)
        } else {
            Found::Other
        };
        entries.push((key.to_owned(), entry));
        found
    }

    /// The compiled program of the key's entry, which must be the most recently used one.
    pub(crate) fn program(&self, key: &str) -> Option<Arc<Program>> {
        let entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        entries
            .iter()
            .rev()
            .find(|(name, _)| name == key)
            .map(|(_, entry)| Arc::clone(&entry.program))
    }

    /// Stores a compiled program, replacing the key's entry, then evicts if needed.
    pub(crate) fn insert(
        &self,
        key: &str,
        digest: Digest,
        source_len: usize,
        program: Arc<Program>,
        now: u64,
    ) {
        if source_len > self.options.max_bytes {
            return;
        }
        let mut entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        entries.retain(|(name, _)| name != key);
        entries.push((
            key.to_owned(),
            Entry {
                digest,
                source_len,
                program,
                compiled_at: now,
            },
        ));
        let mut bytes: usize = entries.iter().map(|(_, entry)| entry.source_len).sum();
        while entries.len() > 1
            && (entries.len() > self.options.max_entries || bytes > self.options.max_bytes)
        {
            let removed = entries[0].1.source_len;
            entries.remove(0);
            bytes = bytes.saturating_sub(removed);
        }
    }

    /// Records that the key was rendered, as PHP rewrites its compiled file on every render.
    pub(crate) fn touch(&self, key: &str, now: u64) {
        let mut entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, entry)) = entries.iter_mut().rev().find(|(name, _)| name == key) {
            entry.compiled_at = now;
        }
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner).len()
    }
}

/// PHP: `StringBladeCompiler::isExpired($viewData)`, plus the content check PHP does not have.
///
/// PHP: forced by `setForceTemplateRecompile`; no compiled file; a TTL of zero; or
/// `time() >= filemtime + secondsTemplateCacheExpires`.
pub(crate) fn string_expired(found: Found, ttl: Option<Duration>, forced: bool, now: u64) -> bool {
    if forced {
        return true;
    }
    match found {
        Found::Missing | Found::Other => true,
        Found::Same(compiled_at) => match ttl {
            None => false,
            Some(ttl) => string_rule(compiled_at, ttl, forced, now),
        },
    }
}

/// The age rule of an entry that holds the template's content.
pub(crate) fn string_rule(compiled_at: u64, ttl: Duration, forced: bool, now: u64) -> bool {
    if forced {
        return true;
    }
    let ttl = ttl.as_secs();
    if ttl == 0 {
        return true;
    }
    now.saturating_sub(compiled_at) >= ttl
}

/// PHP: `DbBladeCompiler::isExpired($path)`, plus the content check PHP does not have.
///
/// PHP: expired while the cache is off; expired without a compiled file, also without an
/// `updated_at`; fresh without an `updated_at`; else expired when
/// `strtotime($model->updated_at) >= filemtime`.
pub(crate) fn db_expired(cache_enabled: bool, found: Found, updated_at: Option<i64>) -> bool {
    if !cache_enabled {
        return true;
    }
    match found {
        Found::Missing | Found::Other => true,
        Found::Same(compiled_at) => match updated_at {
            None => false,
            Some(updated_at) => i128::from(updated_at) >= i128::from(compiled_at),
        },
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;
    use oxblade::{
        engine::Environment,
        loader::{MemoryLoader, Source},
        span::SourceMap,
    };

    /// A compiled program, through the engine's public API.
    pub(crate) fn program() -> Arc<Program> {
        Environment::builder(MemoryLoader::new())
            .build()
            .compile_source(&Source::new("t", "p"), &mut SourceMap::new())
            .unwrap()
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::test_support::program;
    use super::*;

    const COMPILED: u64 = 1_000;

    #[test]
    fn string_rule_matches_php() {
        let ttl = Duration::from_secs(1000);
        // No compiled file: expired. A forced recompile: expired. A TTL of zero: expired.
        assert!(string_expired(Found::Missing, Some(ttl), false, COMPILED));
        assert!(string_expired(Found::Other, Some(ttl), false, COMPILED));
        assert!(string_rule(COMPILED, ttl, true, COMPILED));
        assert!(string_rule(COMPILED, Duration::ZERO, false, COMPILED));
        // TTL 1000: fresh 10 seconds after the compile, expired 2000 seconds after it, and on
        // the boundary, where PHP's time() >= filemtime + ttl holds.
        assert!(!string_rule(COMPILED, ttl, false, COMPILED + 10));
        assert!(string_rule(COMPILED, ttl, false, COMPILED + 2000));
        assert!(string_rule(COMPILED, ttl, false, COMPILED + 1000));
        // Sub-second parts do not count, as with PHP's whole seconds.
        assert!(string_rule(
            COMPILED,
            Duration::from_millis(1500),
            false,
            COMPILED + 2
        ));
        // Without a TTL a matching entry is reused until it is forced.
        assert!(!string_expired(Found::Same(COMPILED), None, false, 9_000_000));
        assert!(string_expired(Found::Same(COMPILED), None, true, COMPILED));
    }

    #[test]
    fn db_rule_matches_php() {
        // The cache is off: always expired.
        assert!(db_expired(false, Found::Same(COMPILED), None));
        // No compiled file: expired, also without an updated_at.
        assert!(db_expired(true, Found::Missing, None));
        assert!(db_expired(true, Found::Other, Some(1)));
        // No updated_at and a file: never expired.
        assert!(!db_expired(true, Found::Same(COMPILED), None));
        // strtotime($updated_at) >= filemtime: expired. Older: fresh.
        assert!(!db_expired(true, Found::Same(COMPILED), Some(999)));
        assert!(db_expired(true, Found::Same(COMPILED), Some(1_000)));
        assert!(db_expired(true, Found::Same(COMPILED), Some(1_700_000_000)));
    }

    #[test]
    fn cache_evicts_least_recently_used_and_bounds_bytes() {
        let cache = Cache::new(
            CacheOptions::default()
                .with_max_entries(2)
                .unwrap()
                .with_max_bytes(1_000_000)
                .unwrap(),
        );
        for (key, text) in [("a", "A"), ("b", "B"), ("c", "C")] {
            cache.insert(key, Digest::of(text), 1, program(), 0);
        }
        assert_eq!(cache.len(), 2);
        // "a" was the least recently used.
        assert_eq!(cache.find("a", Digest::of("A")), Found::Missing);
        assert_eq!(cache.find("b", Digest::of("B")), Found::Same(0));
        cache.insert("d", Digest::of("D"), 1, program(), 0);
        // "b" was just used, so "c" goes.
        assert_eq!(cache.find("c", Digest::of("C")), Found::Missing);
        assert_eq!(cache.find("b", Digest::of("B")), Found::Same(0));

        let small = Cache::new(CacheOptions::default().with_max_bytes(10).unwrap());
        small.insert("big", Digest::of("big"), 11, program(), 0);
        assert_eq!(small.len(), 0);
        small.insert("one", Digest::of("one"), 6, program(), 0);
        small.insert("two", Digest::of("two"), 6, program(), 0);
        assert_eq!(small.find("one", Digest::of("one")), Found::Missing);
        assert_eq!(small.find("two", Digest::of("two")), Found::Same(0));
    }

    #[test]
    fn a_new_entry_replaces_the_key_and_touch_refreshes_its_time() {
        let cache = Cache::new(CacheOptions::default());
        cache.insert("k", Digest::of("old"), 3, program(), 10);
        assert_eq!(cache.find("k", Digest::of("new")), Found::Other);
        cache.insert("k", Digest::of("new"), 3, program(), 20);
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.find("k", Digest::of("new")), Found::Same(20));
        cache.touch("k", 100);
        assert_eq!(cache.find("k", Digest::of("new")), Found::Same(100));
        assert!(cache.program("k").is_some());
        assert!(cache.program("none").is_none());
    }
}

/// The reuse rules against the decisions PHP made for the same situations, as the oracle
/// recorded them in the conformance fixtures.
#[cfg(test)]
mod php_facts {
    use super::*;
    use serde_json::Value as Json;

    fn conformance(group: &str) -> (Vec<Json>, Json) {
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../conformance");
        let cases: Vec<Json> =
            serde_json::from_str(&std::fs::read_to_string(format!("{root}/cases/{group}.json")).unwrap())
                .unwrap();
        let fixtures: Json =
            serde_json::from_str(&std::fs::read_to_string(format!("{root}/fixtures/{group}.json")).unwrap())
                .unwrap();
        (cases, fixtures["cases"].clone())
    }

    fn case<'a>(cases: &'a [Json], fixtures: &'a Json, id: &str) -> (&'a Json, &'a Json) {
        let case = cases.iter().find(|case| case["id"] == id).unwrap();
        (case, &fixtures[id])
    }

    /// The oracle's frozen clock: 2026-12-04 10:00:00 UTC.
    const NOW: u64 = 1_796_378_400;

    #[test]
    fn string_expiry_decisions_match_php() {
        let (cases, fixtures) = conformance("string");
        for id in [
            "string.compiler.is-expired-missing",
            "string.compiler.is-expired-zero",
            "string.compiler.is-expired-forced",
            "string.compiler.is-expired-fresh",
            "string.compiler.is-expired-old",
            "string.compiler.is-expired-compiler-default",
        ] {
            let (case, fixture) = case(&cases, &fixtures, id);
            let setup = &case["setup"];
            // The oracle compiled the template, then aged its file by `age` seconds before
            // asking the compiler. "missing" asked before compiling.
            let age = setup["age"].as_u64().unwrap_or(0);
            let found = if id.ends_with("missing") {
                Found::Missing
            } else {
                Found::Same(NOW.saturating_sub(age))
            };
            // "compiler-default" calls the compiler with data that has no TTL property:
            // PHP inserts 0 there.
            let ttl = if setup["compiler_default_ttl"].as_bool() == Some(true) {
                Duration::ZERO
            } else {
                Duration::from_secs(setup["secondsTemplateCacheExpires"].as_u64().unwrap())
            };
            let forced = setup["force"].as_bool().unwrap_or(false);
            assert_eq!(
                string_expired(found, Some(ttl), forced, NOW),
                fixture["expired"]["checked"].as_bool().unwrap(),
                "{id}"
            );
        }
    }

    #[test]
    fn database_expiry_decisions_match_php() {
        let (cases, fixtures) = conformance("db");
        for id in [
            "db.cache.expiry-older",
            "db.cache.expiry-newer",
            "db.cache.expiry-equal",
            "db.cache.expiry-missing-date",
        ] {
            let (case, fixture) = case(&cases, &fixtures, id);
            let age = case["setup"]["age"].as_u64().unwrap_or(0);
            let updated_at = case["model"]["updated_at"].as_str().map(unix_seconds);
            // PHP asked once with no compiled file, and once with a file aged by `age`.
            assert_eq!(
                db_expired(true, Found::Missing, updated_at),
                fixture["expired"]["missing"].as_bool().unwrap(),
                "{id}: missing file"
            );
            assert_eq!(
                db_expired(true, Found::Same(NOW.saturating_sub(age)), updated_at),
                fixture["expired"]["compiled"].as_bool().unwrap(),
                "{id}: compiled file"
            );
        }
        // The cache switch off is always expired: db.config.cache-off.
        assert!(db_expired(false, Found::Same(NOW), None));
    }

    /// Seconds since the epoch of `YYYY-MM-DD HH:MM:SS`, read as UTC.
    fn unix_seconds(text: &str) -> i64 {
        let parts: Vec<i64> = text
            .split(['-', ' ', ':'])
            .map(|part| part.parse().unwrap())
            .collect();
        let (year, month, day) = (parts[0], parts[1], parts[2]);
        let year = year - i64::from(month <= 2);
        let era = year.div_euclid(400);
        let yoe = year - era * 400;
        let doy = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        (era * 146_097 + doe - 719_468) * 86_400 + parts[3] * 3600 + parts[4] * 60 + parts[5]
    }

    #[test]
    fn the_frozen_clock_is_the_oracle_s() {
        // 2026-12-04 10:00:00 UTC.
        assert_eq!(unix_seconds("2026-12-04 10:00:00"), NOW as i64);
    }
}
