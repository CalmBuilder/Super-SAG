//! Per-service B3 password verification budget. No credentials or IP addresses.
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

const MAX_ACCOUNTS: usize = 10_000;
const THRESHOLD: u8 = 5;
const COOLDOWN: Duration = Duration::from_secs(30);
const IDLE: Duration = Duration::from_secs(900);

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Limit {
    Busy,
    Cooldown(u64),
}
impl std::fmt::Display for Limit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Busy => write!(f, "服务繁忙，请在 1 秒后重试。"),
            Self::Cooldown(seconds) => {
                write!(f, "此账号暂时无法验证口令，请在 {seconds} 秒后重试。")
            }
        }
    }
}
impl std::error::Error for Limit {}

#[derive(Default)]
struct Account {
    pending: u8,
    failures: u8,
    expires: Duration,
}

#[derive(Default)]
struct Table {
    accounts: HashMap<String, Account>,
    next_sweep: Option<Duration>,
}
impl Table {
    fn schedule(&mut self, at: Duration) {
        self.next_sweep = Some(self.next_sweep.map_or(at, |old| old.min(at)));
    }
    fn expire(&mut self, now: Duration) {
        if !self.next_sweep.is_some_and(|at| at <= now) {
            return;
        }
        self.next_sweep = None;
        self.accounts.retain(|_, entry| {
            if entry.failures > 0 && entry.expires <= now {
                entry.failures = 0;
            }
            if entry.failures > 0 {
                self.next_sweep = Some(
                    self.next_sweep
                        .map_or(entry.expires, |old| old.min(entry.expires)),
                );
            }
            entry.pending > 0 || entry.failures > 0
        });
    }
}

pub(crate) struct Gate {
    table: Mutex<Table>,
    permits: Arc<Semaphore>,
    clock: Box<dyn Fn() -> Duration + Send + Sync>,
}
impl Default for Gate {
    fn default() -> Self {
        let start = Instant::now();
        #[cfg(feature = "test-fault-injection")]
        if let Some(path) = std::env::var_os("SAG_TEST_B3_CLOCK_MS_FILE") {
            return Self::new(move || {
                Duration::from_millis(
                    std::fs::read_to_string(&path)
                        .unwrap()
                        .trim()
                        .parse()
                        .unwrap(),
                )
            });
        }
        Self::new(move || start.elapsed())
    }
}

impl Gate {
    fn new(clock: impl Fn() -> Duration + Send + Sync + 'static) -> Self {
        Self {
            table: Mutex::default(),
            permits: Arc::new(Semaphore::new(2)),
            clock: Box::new(clock),
        }
    }
    pub(crate) fn permit(&self) -> Result<OwnedSemaphorePermit, Limit> {
        self.permits
            .clone()
            .try_acquire_owned()
            .map_err(|_| Limit::Busy)
    }
    pub(crate) fn begin(self: &Arc<Self>, login: &str) -> Result<Attempt, Limit> {
        let key = login.trim().to_lowercase();
        let mut table = self.table.lock().unwrap();
        let now = (self.clock)();
        table.expire(now);
        if let Some(entry) = table.accounts.get(&key) {
            if entry.failures == THRESHOLD {
                let left = entry.expires - now;
                return Err(Limit::Cooldown(
                    left.as_secs() + u64::from(left.subsec_nanos() != 0),
                ));
            }
        } else if table.accounts.len() >= MAX_ACCOUNTS {
            return Err(Limit::Busy);
        }
        let permit = self.permit()?;
        table.accounts.entry(key.clone()).or_default().pending += 1;
        Ok(Attempt {
            gate: self.clone(),
            key,
            _permit: permit,
            outcome: None,
        })
    }
}

// Move the permit into spawn_blocking. A disconnected client cannot free a
// hashing slot early. Dropping an unverified attempt never records a failure.
pub(crate) struct Attempt {
    gate: Arc<Gate>,
    key: String,
    _permit: OwnedSemaphorePermit,
    outcome: Option<bool>,
}
impl Attempt {
    pub(super) fn key(&self) -> &str {
        &self.key
    }
    pub(super) fn finish(mut self, success: bool) {
        self.outcome = Some(success);
    }
}
impl Drop for Attempt {
    fn drop(&mut self) {
        let mut table = self.gate.table.lock().unwrap();
        let now = (self.gate.clock)();
        table.expire(now);
        let account = table
            .accounts
            .get_mut(&self.key)
            .expect("in-flight account");
        account.pending -= 1;
        match self.outcome {
            Some(true) => account.failures = 0,
            Some(false) if account.failures < THRESHOLD => {
                account.failures += 1;
                account.expires = now
                    + if account.failures == THRESHOLD {
                        COOLDOWN
                    } else {
                        IDLE
                    };
                let expires = account.expires;
                table.schedule(expires);
                return;
            }
            _ => {}
        }
        if account.pending == 0 && account.failures == 0 {
            table.accounts.remove(&self.key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn fixture() -> (Arc<Gate>, impl Fn(u64)) {
        let clock = Arc::new(AtomicU64::new(0));
        let reader = clock.clone();
        (
            Arc::new(Gate::new(move || {
                Duration::from_millis(reader.load(Ordering::SeqCst))
            })),
            move |ms| clock.store(ms, Ordering::SeqCst),
        )
    }
    fn fail(gate: &Arc<Gate>, key: &str, n: u8) {
        for _ in 0..n {
            gate.begin(key).unwrap().finish(false)
        }
    }
    #[test]
    fn threshold_rounding_repeat_and_shared_exit() {
        let (gate, set) = fixture();
        for base in [0, 30_000] {
            fail(&gate, " Alice ", 4);
            gate.begin("aLiCe").unwrap().finish(false);
            let x = gate.begin("bob").unwrap();
            let y = gate.begin("carol").unwrap();
            assert_eq!(gate.begin("d").err(), Some(Limit::Busy));
            for (ms, expected) in [(0, 30), (1, 30), (1000, 29), (29_000, 1), (29_999, 1)] {
                set(base + ms);
                assert_eq!(gate.begin("ALICE").err(), Some(Limit::Cooldown(expected)));
            }
            x.finish(true);
            y.finish(true);
            set(base + 30_000);
            gate.begin("alice").unwrap().finish(true);
        }
    }
    #[test]
    fn concurrent_results_commit_in_both_orders() {
        for success_first in [true, false] {
            let (gate, _) = fixture();
            fail(&gate, "a", 4);
            let success = gate.begin("a").unwrap();
            let failure = gate.begin("A").unwrap();
            if success_first {
                success.finish(true);
                failure.finish(false);
                fail(&gate, "a", 4);
                assert_eq!(gate.begin("a").err(), Some(Limit::Cooldown(30)));
            } else {
                failure.finish(false);
                assert_eq!(gate.begin("a").err(), Some(Limit::Cooldown(30)));
                success.finish(true);
                fail(&gate, "a", 4);
                gate.begin("a").unwrap().finish(true);
            }
        }
    }
    #[test]
    fn late_failure_does_not_extend_cooldown() {
        let (gate, set) = fixture();
        fail(&gate, "a", 4);
        let late = gate.begin("a").unwrap();
        fail(&gate, "a", 1);
        set(29_000);
        late.finish(false);
        assert_eq!(gate.begin("a").err(), Some(Limit::Cooldown(1)));
        set(30_000);
        fail(&gate, "a", 1);
    }
    #[test]
    fn capacity_idle_cleanup_and_in_flight_reservations() {
        let (gate, set) = fixture();
        fail(&gate, "old", 4);
        for i in 1..MAX_ACCOUNTS {
            fail(&gate, &i.to_string(), 1);
        }
        set(899_999);
        assert_eq!(gate.begin("new").err(), Some(Limit::Busy));
        let pending = gate.begin("1").unwrap();
        fail(&gate, "2", 4);
        set(900_000);
        fail(&gate, "new", 1);
        assert_eq!(gate.table.lock().unwrap().accounts.len(), 3);
        assert_eq!(gate.begin("2").err(), Some(Limit::Cooldown(30)));
        pending.finish(true);
        fail(&gate, "old", 4);
        drop(gate.begin("old").unwrap());
        gate.begin("old").unwrap().finish(true);
        assert_eq!(gate.table.lock().unwrap().accounts.len(), 2);
    }
    #[test]
    fn unverified_attempts_neither_count_nor_clear() {
        let (gate, _) = fixture();
        fail(&gate, "a", 4);
        for _ in 0..6 {
            drop(gate.begin("a").unwrap())
        }
        let a = gate.permit().unwrap();
        let b = gate.permit().unwrap();
        assert_eq!(gate.begin("a").err(), Some(Limit::Busy));
        drop((a, b));
        fail(&gate, "a", 1);
        assert_eq!(gate.begin("a").err(), Some(Limit::Cooldown(30)));
        let (restart, _) = fixture();
        restart.begin("a").unwrap().finish(true);
    }
}
