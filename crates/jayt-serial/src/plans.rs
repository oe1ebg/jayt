//! The table of write plans that both front ends keep (`jayt mcp` and the desktop application): a plan that passed its
//! dry run waits here for its write under an id nobody can guess. The id is single use, bound to nothing but the plan it
//! names, and valid for a fixed time; at most a fixed number of plans wait at the same time.
//!
//! The table is sans-IO and std only. What a refusal says, and which reason code it carries, stays with the front end:
//! the table returns a typed [`PlanError`].

use std::collections::HashMap;
use std::hash::{BuildHasher, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// A plan the table can hold: it carries its own expiry, which the table sets when the plan is issued.
pub trait Timed {
    /// The moment the plan stops being valid.
    fn expires(&self) -> Instant;
    /// Set by the table to now plus the lifetime when the plan is issued.
    fn set_expires(&mut self, at: Instant);
}

/// Why the table refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PlanError {
    /// The table holds the limit of plans already.
    #[error("{limit} plans wait for their write already")]
    TableFull { limit: usize },
    /// No plan has this id (never issued, used, or expired and dropped).
    #[error("unknown plan id")]
    Unknown,
    /// The plan was valid once; it is removed now.
    #[error("the plan has expired")]
    Expired,
}

/// The open plans: a thread-safe map from id to plan with a lifetime and a limit.
pub struct PlanTable<P> {
    lifetime: Duration,
    limit: usize,
    plans: Mutex<HashMap<String, P>>,
}

impl<P: Timed> PlanTable<P> {
    pub fn new(lifetime: Duration, limit: usize) -> PlanTable<P> {
        PlanTable {
            lifetime,
            limit,
            plans: Mutex::new(HashMap::new()),
        }
    }

    /// The map itself, for the tests of a front end (they read and change a plan in place). A poisoned lock is recovered.
    pub fn entries(&self) -> MutexGuard<'_, HashMap<String, P>> {
        self.plans.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The number of plans in the table now (expired ones that nothing has dropped yet included).
    pub fn open(&self) -> usize {
        self.entries().len()
    }

    /// Keep a plan and return its id. Expired plans are dropped first.
    pub fn issue(&self, mut plan: P) -> Result<String, PlanError> {
        let mut plans = self.entries();
        let now = Instant::now();
        plans.retain(|_, p| p.expires() > now);
        if plans.len() >= self.limit {
            return Err(PlanError::TableFull { limit: self.limit });
        }
        plan.set_expires(now + self.lifetime);
        let id = new_plan_id();
        plans.insert(id.clone(), plan);
        Ok(id)
    }

    /// Take a plan out of the table: the id is single use, also when the plan then turns out to be expired.
    pub fn take(&self, id: &str) -> Result<P, PlanError> {
        let Some(plan) = self.entries().remove(id) else {
            return Err(PlanError::Unknown);
        };
        if Instant::now() >= plan.expires() {
            return Err(PlanError::Expired);
        }
        Ok(plan)
    }

    /// Look at an open plan without using it up. An expired plan is removed.
    pub fn peek<R>(&self, id: &str, look: impl FnOnce(&P) -> R) -> Result<R, PlanError> {
        let mut plans = self.entries();
        match plans.get(id) {
            None => Err(PlanError::Unknown),
            Some(p) if Instant::now() >= p.expires() => {
                plans.remove(id);
                Err(PlanError::Expired)
            }
            Some(p) => Ok(look(p)),
        }
    }
}

/// An id nobody can guess: four values of the keyed hash that `std` seeds from the operating system for every process,
/// over a counter, the clock and the process id. (No dependency is added for it; the id binds a write to its plan, it is
/// not a secret between users.)
pub fn new_plan_id() -> String {
    static N: AtomicU64 = AtomicU64::new(0);
    let state = std::collections::hash_map::RandomState::new();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let n = N.fetch_add(1, Ordering::Relaxed);
    let mut id = String::from("jayt-plan-");
    for i in 0..4u64 {
        let mut h = state.build_hasher();
        h.write_u64(n);
        h.write_u64(i);
        h.write_u128(nanos);
        h.write_u32(std::process::id());
        id.push_str(&format!("{:016x}", h.finish()));
    }
    id
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::sync::Arc;

    const LIMIT: usize = 16;
    const LONG: Duration = Duration::from_secs(600);

    #[derive(Debug, PartialEq)]
    struct Dummy {
        tag: u32,
        expires: Instant,
    }

    impl Timed for Dummy {
        fn expires(&self) -> Instant {
            self.expires
        }
        fn set_expires(&mut self, at: Instant) {
            self.expires = at;
        }
    }

    fn dummy(tag: u32) -> Dummy {
        Dummy {
            tag,
            expires: Instant::now(),
        }
    }

    fn table(lifetime: Duration) -> PlanTable<Dummy> {
        PlanTable::new(lifetime, LIMIT)
    }

    #[test]
    fn an_id_has_the_documented_shape() {
        let id = new_plan_id();
        assert!(id.starts_with("jayt-plan-"));
        assert_eq!(id.len(), 74);
        let rest = &id["jayt-plan-".len()..];
        assert_eq!(rest.len(), 64);
        assert!(rest.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')));
    }

    #[test]
    fn ids_differ_within_and_across_tables() {
        let (a, b) = (table(LONG), table(LONG));
        let mut seen = HashSet::new();
        for i in 0..8 {
            assert!(seen.insert(a.issue(dummy(i)).unwrap()));
            assert!(seen.insert(b.issue(dummy(i)).unwrap()));
        }
        assert_eq!(seen.len(), 16);
    }

    #[test]
    fn expired_plans_make_room() {
        let t = table(Duration::ZERO);
        for i in 0..2 * LIMIT as u32 {
            t.issue(dummy(i)).unwrap();
        }
    }

    #[test]
    fn the_limit_refuses_and_frees_up() {
        let t = table(LONG);
        let mut ids = Vec::new();
        for i in 0..LIMIT as u32 {
            ids.push(t.issue(dummy(i)).unwrap());
        }
        assert_eq!(
            t.issue(dummy(99)).unwrap_err(),
            PlanError::TableFull { limit: 16 }
        );
        assert_eq!(t.open(), LIMIT);
        t.take(&ids[0]).unwrap();
        t.issue(dummy(100)).unwrap();
        assert_eq!(t.open(), LIMIT);
        // one plan expires: make it expire in place
        let id = ids[1].clone();
        t.entries().get_mut(&id).unwrap().expires = Instant::now();
        t.issue(dummy(101)).unwrap();
        assert_eq!(t.open(), LIMIT);
        assert_eq!(t.take(&id).unwrap_err(), PlanError::Unknown);
    }

    #[test]
    fn a_plan_is_single_use() {
        let t = table(LONG);
        let id = t.issue(dummy(7)).unwrap();
        assert_eq!(t.take(&id).unwrap().tag, 7);
        assert_eq!(t.take(&id).unwrap_err(), PlanError::Unknown);
    }

    #[test]
    fn an_expired_plan_is_removed_by_take() {
        let t = table(Duration::ZERO);
        let id = t.issue(dummy(1)).unwrap();
        assert_eq!(t.take(&id).unwrap_err(), PlanError::Expired);
        assert_eq!(t.open(), 0);
        assert_eq!(t.take(&id).unwrap_err(), PlanError::Unknown);
    }

    #[test]
    fn empty_and_prefix_only_ids_are_unknown() {
        let t = table(LONG);
        t.issue(dummy(1)).unwrap();
        assert_eq!(t.take("").unwrap_err(), PlanError::Unknown);
        assert_eq!(t.take("jayt-plan-").unwrap_err(), PlanError::Unknown);
    }

    #[test]
    fn peek_does_not_use_the_plan_up() {
        let t = table(LONG);
        let id = t.issue(dummy(5)).unwrap();
        assert_eq!(t.peek(&id, |p| p.tag).unwrap(), 5);
        assert_eq!(t.peek(&id, |p| p.tag).unwrap(), 5);
        assert_eq!(t.open(), 1);
        assert_eq!(t.take(&id).unwrap().tag, 5);
    }

    #[test]
    fn peek_removes_an_expired_plan() {
        let t = table(Duration::ZERO);
        let id = t.issue(dummy(1)).unwrap();
        assert_eq!(t.peek(&id, |p| p.tag).unwrap_err(), PlanError::Expired);
        assert_eq!(t.open(), 0);
        assert_eq!(t.take(&id).unwrap_err(), PlanError::Unknown);
    }

    #[test]
    fn peek_of_an_unknown_id_is_unknown() {
        let t = table(LONG);
        assert_eq!(t.peek("nope", |p| p.tag).unwrap_err(), PlanError::Unknown);
    }

    #[test]
    fn a_poisoned_lock_is_recovered() {
        let t = Arc::new(table(LONG));
        let id = t.issue(dummy(3)).unwrap();
        let held = Arc::clone(&t);
        let joined = std::thread::spawn(move || {
            let _guard = held.entries();
            panic!("poison the lock on purpose");
        })
        .join();
        assert!(joined.is_err());
        assert!(t.plans.is_poisoned());
        assert_eq!(t.peek(&id, |p| p.tag).unwrap(), 3);
        let other = t.issue(dummy(4)).unwrap();
        assert_eq!(t.take(&other).unwrap().tag, 4);
        assert_eq!(t.take(&id).unwrap().tag, 3);
    }
}
