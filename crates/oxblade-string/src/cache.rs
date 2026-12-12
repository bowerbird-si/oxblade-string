//! The compiled-template cache and the rules for reusing a compiled template.

use std::{
    fmt,
    sync::{Arc, Mutex, PoisonError},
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
pub struct StepClock(Mutex<u64>);

impl StepClock {
    /// A clock at a given time, in seconds since the Unix epoch.
    #[must_use]
    pub fn at(seconds: u64) -> Self {
        Self(Mutex::new(seconds))
    }

    /// Moves the clock forward. At the largest second it can hold, it stays there.
    pub fn advance(&self, seconds: u64) {
        let mut now = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        *now = now.saturating_add(seconds);
    }
}

impl Clock for StepClock {
    fn now(&self) -> u64 {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner)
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

    /// The most template source kept, in bytes, keys included. Default: 8 MiB.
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

    /// Sets the default reuse time of string templates. Zero recompiles every string
    /// template on every render.
    #[must_use]
    pub fn with_default_expires(self, ttl: Duration) -> Self {
        Self {
            default_expires: ttl,
            ..self
        }
    }
}

/// The longest cache key a template may give. Longer keys are refused when the template
/// is rendered: the cache would otherwise hold every byte of them.
pub(crate) const MAX_KEY_BYTES: usize = 1024;

/// The inputs a compiled program and its diagnostics depend on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Identity {
    content: [u8; 32],
    file: oxblade::span::FileId,
    config: oxblade::loader::CompileConfig,
}

impl Identity {
    pub(crate) fn new(
        source: &str,
        prepared: &str,
        file: oxblade::span::FileId,
        config: &oxblade::loader::CompileConfig,
    ) -> Self {
        let mut hasher = Sha256::new();
        hasher.update((source.len() as u64).to_le_bytes());
        hasher.update(source.as_bytes());
        hasher.update(prepared.as_bytes());
        Self {
            content: hasher.finalize().into(),
            file,
            config: config.clone(),
        }
    }

    #[cfg(test)]
    fn of_parts(source: &str, prepared: &str) -> Self {
        Self::new(
            source,
            prepared,
            oxblade::span::FileId(0),
            &oxblade::loader::CompileConfig::default(),
        )
    }
}

struct Entry {
    identity: Identity,
    /// The template source and the key it is stored under.
    bytes: usize,
    program: Arc<Program>,
    compiled_at: u64,
    generation: u64,
}

/// A compiled program the key holds for the content that was asked for.
///
/// The program is taken under the cache's lock together with the checks that admit it, so
/// it is the one those checks saw, whatever another render stores in the meantime.
#[derive(Clone)]
pub(crate) struct Reused {
    /// When the entry was compiled, or last rendered for a model field.
    pub(crate) compiled_at: u64,
    /// Which version of the key's entry: every store gives a new one.
    pub(crate) generation: u64,
    /// The compiled program.
    pub(crate) program: Arc<Program>,
}

/// What a key holds for the content that was asked for.
#[derive(Clone)]
pub(crate) enum Found {
    /// The key holds the same content.
    Same(Reused),
    /// The key holds other content.
    Other,
    /// The key has no entry.
    Missing,
}

impl PartialEq for Found {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Found::Same(left), Found::Same(right)) => {
                left.generation == right.generation && left.compiled_at == right.compiled_at
            }
            (Found::Other, Found::Other) | (Found::Missing, Found::Missing) => true,
            _ => false,
        }
    }
}

impl fmt::Debug for Found {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Found::Same(reused) => f
                .debug_struct("Same")
                .field("compiled_at", &reused.compiled_at)
                .field("generation", &reused.generation)
                .finish(),
            Found::Other => f.write_str("Other"),
            Found::Missing => f.write_str("Missing"),
        }
    }
}

struct State {
    entries: Vec<(String, Entry)>,
    next_generation: u64,
    options: CacheOptions,
    clock: Arc<dyn Clock>,
}

/// Compiled templates, one per cache key, least recently used first.
pub(crate) struct Cache {
    state: Mutex<State>,
}

impl Cache {
    pub(crate) fn new(options: CacheOptions, clock: Arc<dyn Clock>) -> Self {
        Self {
            state: Mutex::new(State {
                entries: Vec::new(),
                next_generation: 0,
                options,
                clock,
            }),
        }
    }

    /// A cache on the system clock, for tests.
    #[cfg(test)]
    pub(crate) fn for_tests(options: CacheOptions) -> Self {
        Self::new(options, Arc::new(SystemClock))
    }

    pub(crate) fn options(&self) -> CacheOptions {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).options
    }

    pub(crate) fn now(&self) -> u64 {
        // The clock is taken under the lock and read after it: an application's clock may
        // ask the cache for its settings.
        let clock = Arc::clone(&self.state.lock().unwrap_or_else(PoisonError::into_inner).clock);
        clock.now()
    }

    /// Sets the size and the default reuse time, while the engine is being built. Entries
    /// kept under the old settings are dropped.
    pub(crate) fn set_options(&self, options: CacheOptions) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.options = options;
        state.entries.clear();
    }

    /// Sets the clock the reuse rules read, while the engine is being built.
    pub(crate) fn set_clock(&self, clock: Arc<dyn Clock>) {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).clock = clock;
    }

    /// Looks a key up, marks its entry as recently used, and reports what it holds. A
    /// matching entry comes with its program.
    pub(crate) fn find(&self, key: &str, identity: &Identity) -> Found {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(index) = state.entries.iter().position(|(name, _)| name == key) else {
            return Found::Missing;
        };
        let (name, entry) = state.entries.remove(index);
        let found = if &entry.identity == identity {
            Found::Same(Reused {
                compiled_at: entry.compiled_at,
                generation: entry.generation,
                program: Arc::clone(&entry.program),
            })
        } else {
            Found::Other
        };
        state.entries.push((name, entry));
        found
    }

    /// Stores a compiled program under the key, replacing the key's entry, then evicts if
    /// needed. Returns the entry's generation, or `None` when it would not fit and is not kept.
    pub(crate) fn insert(
        &self,
        key: &str,
        identity: Identity,
        source_len: usize,
        program: Arc<Program>,
        now: u64,
    ) -> Option<u64> {
        let bytes = source_len.saturating_add(key.len());
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if bytes > state.options.max_bytes {
            return None;
        }
        let generation = state.next_generation;
        state.next_generation = state.next_generation.wrapping_add(1);
        state.entries.retain(|(name, _)| name != key);
        state.entries.push((
            key.to_owned(),
            Entry {
                identity,
                bytes,
                program,
                compiled_at: now,
                generation,
            },
        ));
        let mut total = state
            .entries
            .iter()
            .fold(0usize, |total, (_, entry)| total.saturating_add(entry.bytes));
        while state.entries.len() > 1
            && (state.entries.len() > state.options.max_entries || total > state.options.max_bytes)
        {
            let removed = state.entries.remove(0).1.bytes;
            total = total.saturating_sub(removed);
        }
        Some(generation)
    }

    /// Records that an entry was rendered, as PHP rewrites its compiled file on every
    /// render of a model field. Only the entry stored under this generation is refreshed:
    /// one that replaced it meanwhile keeps its own time.
    pub(crate) fn touch(&self, generation: u64, now: u64) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, entry)) = state
            .entries
            .iter_mut()
            .find(|(_, entry)| entry.generation == generation)
        {
            // A render that finishes after a later one leaves the later time in place.
            entry.compiled_at = entry.compiled_at.max(now);
        }
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entries
            .len()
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
        Found::Same(reused) => match ttl {
            None => false,
            Some(ttl) => string_rule(reused.compiled_at, ttl, forced, now),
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
        Found::Same(reused) => match updated_at {
            None => false,
            Some(updated_at) => i128::from(updated_at) >= i128::from(reused.compiled_at),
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

    /// The compiled time of a matching entry.
    fn same(found: Found) -> u64 {
        match found {
            Found::Same(reused) => reused.compiled_at,
            Found::Other | Found::Missing => panic!("the key does not hold the content"),
        }
    }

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
    }

    #[test]
    fn db_rule_matches_php() {
        // The cache is off: always expired.
        assert!(db_expired(false, Found::Same(same_at(COMPILED)), None));
        // No compiled file: expired, also without an updated_at.
        assert!(db_expired(true, Found::Missing, None));
        assert!(db_expired(true, Found::Other, Some(1)));
        // No updated_at and a file: never expired.
        assert!(!db_expired(true, Found::Same(same_at(COMPILED)), None));
        // strtotime($updated_at) >= filemtime: expired. Older: fresh.
        assert!(!db_expired(true, Found::Same(same_at(COMPILED)), Some(999)));
        assert!(db_expired(true, Found::Same(same_at(COMPILED)), Some(1_000)));
        assert!(db_expired(
            true,
            Found::Same(same_at(COMPILED)),
            Some(1_700_000_000)
        ));
    }

    /// A matching entry compiled at a time.
    fn same_at(compiled_at: u64) -> Reused {
        Reused {
            compiled_at,
            generation: 0,
            program: program(),
        }
    }

    #[test]
    fn cache_evicts_least_recently_used_and_bounds_bytes() {
        let cache = Cache::for_tests(
            CacheOptions::default()
                .with_max_entries(2)
                .unwrap()
                .with_max_bytes(1_000_000)
                .unwrap(),
        );
        for (key, text) in [("a", "A"), ("b", "B"), ("c", "C")] {
            cache.insert(key, Identity::of_parts(text, text), 1, program(), 0);
        }
        assert_eq!(cache.len(), 2);
        // "a" was the least recently used.
        assert_eq!(cache.find("a", &Identity::of_parts("A", "A")), Found::Missing);
        assert_eq!(same(cache.find("b", &Identity::of_parts("B", "B"))), 0);
        cache.insert("d", Identity::of_parts("D", "D"), 1, program(), 0);
        // "b" was just used, so "c" goes.
        assert_eq!(cache.find("c", &Identity::of_parts("C", "C")), Found::Missing);
        assert_eq!(same(cache.find("b", &Identity::of_parts("B", "B"))), 0);

        let small = Cache::for_tests(CacheOptions::default().with_max_bytes(10).unwrap());
        assert_eq!(
            small.insert("big", Identity::of_parts("big", "big"), 11, program(), 0),
            None
        );
        assert_eq!(small.len(), 0);
        // The key's bytes count: a key as long as the limit leaves no room for a template.
        let long_key = "k".repeat(10);
        assert_eq!(
            small.insert(&long_key, Identity::of_parts("x", "x"), 1, program(), 0),
            None
        );
        small.insert("one", Identity::of_parts("one", "one"), 6, program(), 0);
        small.insert("two", Identity::of_parts("two", "two"), 6, program(), 0);
        assert_eq!(
            small.find("one", &Identity::of_parts("one", "one")),
            Found::Missing
        );
        assert_eq!(same(small.find("two", &Identity::of_parts("two", "two"))), 0);
    }

    #[test]
    fn a_new_entry_replaces_the_key_and_only_its_generation_is_touched() {
        let cache = Cache::for_tests(CacheOptions::default());
        let first = cache
            .insert("k", Identity::of_parts("old", "old"), 3, program(), 10)
            .unwrap();
        assert_eq!(cache.find("k", &Identity::of_parts("new", "new")), Found::Other);
        let second = cache
            .insert("k", Identity::of_parts("new", "new"), 3, program(), 20)
            .unwrap();
        assert_ne!(first, second);
        assert_eq!(cache.len(), 1);
        assert_eq!(same(cache.find("k", &Identity::of_parts("new", "new"))), 20);
        // A render that started before the replacement finishes afterwards: it refreshes
        // the entry it rendered, which is gone, and leaves the new entry's time alone.
        cache.touch(first, 100);
        assert_eq!(same(cache.find("k", &Identity::of_parts("new", "new"))), 20);
        cache.touch(second, 100);
        assert_eq!(same(cache.find("k", &Identity::of_parts("new", "new"))), 100);
        // An entry that was never stored, because it would not fit, has nothing to refresh.
        cache.touch(999, 500);
        assert_eq!(same(cache.find("k", &Identity::of_parts("new", "new"))), 100);
    }

    #[test]
    fn a_validated_program_survives_a_replacement_of_its_key() {
        // The race in the reuse rule: a render validated the entry, and another render
        // replaced it before the first used the program. The program the first render holds
        // is the one its checks saw.
        let cache = Cache::for_tests(CacheOptions::default());
        cache.insert("k", Identity::of_parts("A", "A"), 1, program(), 0);
        let Found::Same(reused) = cache.find("k", &Identity::of_parts("A", "A")) else {
            panic!("the key holds the content");
        };
        let held = Arc::clone(&reused.program);
        cache.insert("k", Identity::of_parts("B", "B"), 1, program(), 0);
        assert!(Arc::ptr_eq(&held, &reused.program));
        assert_eq!(cache.find("k", &Identity::of_parts("A", "A")), Found::Other);
        assert_eq!(same(cache.find("k", &Identity::of_parts("B", "B"))), 0);
    }

    /// The same content prepared differently is other content, and so is the reverse.
    #[test]
    fn the_digest_covers_the_template_and_what_the_engine_prepared() {
        assert_ne!(Identity::of_parts("a", "b"), Identity::of_parts("ab", ""));
        assert_ne!(Identity::of_parts("a", "a"), Identity::of_parts("b", "a"));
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
                Found::Same(Reused {
                    compiled_at: NOW.saturating_sub(age),
                    generation: 0,
                    program: test_support::program(),
                })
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
        // A matching entry is not expired without a TTL and without force, a case the
        // oracle records as fresh for its default TTL.
        assert!(!string_expired(
            Found::Same(Reused {
                compiled_at: NOW,
                generation: 0,
                program: test_support::program()
            }),
            None,
            false,
            NOW + 900_000
        ));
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
                db_expired(
                    true,
                    Found::Same(Reused {
                        compiled_at: NOW.saturating_sub(age),
                        generation: 0,
                        program: test_support::program()
                    }),
                    updated_at
                ),
                fixture["expired"]["compiled"].as_bool().unwrap(),
                "{id}: compiled file"
            );
        }
        // The cache switch off is always expired: db.config.cache-off.
        assert!(db_expired(
            false,
            Found::Same(Reused {
                compiled_at: NOW,
                generation: 0,
                program: test_support::program()
            }),
            None
        ));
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

#[cfg(test)]
mod clock_tests {
    use super::*;

    #[test]
    fn the_step_clock_stays_at_its_largest_second() {
        let clock = StepClock::at(u64::MAX - 1);
        clock.advance(1);
        assert_eq!(clock.now(), u64::MAX);
        clock.advance(10);
        assert_eq!(clock.now(), u64::MAX);
    }

    #[test]
    fn a_touch_never_moves_an_entry_backwards() {
        let cache = Cache::for_tests(CacheOptions::default());
        let generation = cache
            .insert("k", Identity::of_parts("a", "a"), 1, test_support::program(), 10)
            .unwrap();
        cache.touch(generation, 30);
        // A render that started earlier finishes later.
        cache.touch(generation, 20);
        let found = cache.find("k", &Identity::of_parts("a", "a"));
        let Found::Same(reused) = found else {
            panic!("the key holds the content");
        };
        assert_eq!(reused.compiled_at, 30);
    }
}
