//! In-memory rate limits and upload/search concurrency permits (SERVER sections 4.8 and 8).

use std::collections::HashMap;
use std::hash::Hash;
use std::net::{IpAddr, Ipv6Addr};
use std::sync::{Arc, Mutex};
#[cfg(test)]
use std::time::Duration;
use std::time::Instant;

use tokio::sync::{OwnedSemaphorePermit, Semaphore};

const MAX_BUCKETS: usize = 10_000;

/// Clock abstraction so token buckets can be tested deterministically.
pub trait Clock: Send + Sync {
    /// Returns the current monotonic instant.
    fn now(&self) -> Instant;
}

/// Real monotonic clock backed by `std::time::Instant`.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Instant {
        Instant::now()
    }
}

/// Normalizes a client IP address for rate-limit bucketing (SERVER section 4.8).
///
/// IPv4-mapped IPv6 (`::ffff:x.x.x.x`) becomes its IPv4 address; all other IPv6 addresses are
/// bucketed by their `/64` prefix.
pub fn normalize_ip_bucket(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V4(v4) => IpAddr::V4(v4),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => IpAddr::V4(v4),
            None => {
                let segments = v6.segments();
                IpAddr::V6(Ipv6Addr::new(
                    segments[0],
                    segments[1],
                    segments[2],
                    segments[3],
                    0,
                    0,
                    0,
                    0,
                ))
            }
        },
    }
}

/// Normalizes a client IP address for logging (unmaps IPv4-mapped IPv6, keeps full IPv6 host).
pub fn display_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(IpAddr::V6(v6), IpAddr::V4),
        IpAddr::V4(v4) => IpAddr::V4(v4),
    }
}

#[derive(Debug, Clone)]
struct Bucket {
    tokens: f64,
    last: Instant,
}

/// Per-key token bucket rate limiter with a capacity of one minute's requests.
#[derive(Debug)]
pub struct RateLimiter<K, C = SystemClock> {
    capacity: f64,
    refill_per_sec: f64,
    clock: C,
    buckets: Mutex<HashMap<K, Bucket>>,
}

impl<K: Eq + Hash> RateLimiter<K, SystemClock> {
    /// Creates a rate limiter using the system monotonic clock.
    pub fn new(requests_per_minute: u64) -> Self {
        Self::with_clock(requests_per_minute, SystemClock)
    }
}

impl<K: Eq + Hash, C: Clock> RateLimiter<K, C> {
    /// Creates a rate limiter using a custom clock.
    pub fn with_clock(requests_per_minute: u64, clock: C) -> Self {
        let capacity = requests_per_minute as f64;
        Self {
            capacity,
            refill_per_sec: capacity / 60.0,
            clock,
            buckets: Mutex::new(HashMap::new()),
        }
    }

    /// Consumes one token for `key`, or returns `Err(retry_after_s)` (at least 1).
    pub fn take(&self, key: K) -> Result<(), u64> {
        let now = self.clock.now();
        let mut map = self
            .buckets
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        if map.len() > MAX_BUCKETS {
            map.retain(|_, bucket| {
                let elapsed = now.saturating_duration_since(bucket.last).as_secs_f64();
                let refilled = (bucket.tokens + elapsed * self.refill_per_sec).min(self.capacity);
                refilled < self.capacity
            });
        }

        let bucket = map.entry(key).or_insert_with(|| Bucket {
            tokens: self.capacity,
            last: now,
        });
        let elapsed = now.saturating_duration_since(bucket.last).as_secs_f64();
        bucket.tokens = (bucket.tokens + elapsed * self.refill_per_sec).min(self.capacity);
        bucket.last = now;

        if bucket.tokens >= 1.0 {
            bucket.tokens -= 1.0;
            Ok(())
        } else {
            let needed = 1.0 - bucket.tokens;
            let wait_secs = (needed / self.refill_per_sec).ceil();
            let retry_after = if wait_secs.is_finite() && wait_secs >= 1.0 {
                wait_secs as u64
            } else {
                1
            };
            Err(retry_after.max(1))
        }
    }

    /// Number of tracked buckets (for tests).
    #[cfg(test)]
    fn len(&self) -> usize {
        self.buckets
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len()
    }
}

/// Non-queueing concurrency permits for uploads and searches.
#[derive(Debug, Clone)]
pub struct Permits {
    uploads: Arc<Semaphore>,
    searches: Arc<Semaphore>,
}

impl Permits {
    /// Creates upload and search permit pools.
    pub fn new(max_uploads: u64, max_searches: u64) -> Self {
        Self {
            uploads: Arc::new(Semaphore::new(
                usize::try_from(max_uploads).unwrap_or(usize::MAX),
            )),
            searches: Arc::new(Semaphore::new(
                usize::try_from(max_searches).unwrap_or(usize::MAX),
            )),
        }
    }

    /// Tries to acquire an upload permit without queueing; returns `Err(5)` when full.
    pub fn try_upload(&self) -> Result<OwnedSemaphorePermit, u64> {
        Arc::clone(&self.uploads).try_acquire_owned().map_err(|_| 5)
    }

    /// Tries to acquire a search permit without queueing; returns `Err(1)` when full.
    pub fn try_search(&self) -> Result<OwnedSemaphorePermit, u64> {
        Arc::clone(&self.searches)
            .try_acquire_owned()
            .map_err(|_| 1)
    }
}

/// Advances a test duration helper for unit tests.
#[cfg(test)]
#[derive(Debug)]
struct FakeClock(Mutex<Instant>);

#[cfg(test)]
impl FakeClock {
    fn new() -> Self {
        Self(Mutex::new(Instant::now()))
    }

    fn advance(&self, delta: Duration) {
        let mut guard = self.0.lock().unwrap();
        *guard += delta;
    }
}

#[cfg(test)]
impl Clock for &FakeClock {
    fn now(&self) -> Instant {
        *self.0.lock().unwrap()
    }
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use super::*;

    #[test]
    fn ipv4_mapped_and_ipv6_prefix_bucketing() {
        let v4: IpAddr = "203.0.113.7".parse().unwrap();
        let mapped: IpAddr = "::ffff:203.0.113.7".parse().unwrap();
        let other_mapped: IpAddr = "::ffff:203.0.113.8".parse().unwrap();
        assert_eq!(normalize_ip_bucket(v4), normalize_ip_bucket(mapped));
        assert_ne!(
            normalize_ip_bucket(mapped),
            normalize_ip_bucket(other_mapped)
        );
        assert_eq!(
            normalize_ip_bucket(mapped),
            IpAddr::V4(Ipv4Addr::new(203, 0, 113, 7))
        );

        let v6_a: IpAddr = "2001:db8:abcd:0012::1".parse().unwrap();
        let v6_b: IpAddr = "2001:db8:abcd:0012:ffff::9".parse().unwrap();
        let v6_other: IpAddr = "2001:db8:abcd:0013::1".parse().unwrap();
        assert_eq!(normalize_ip_bucket(v6_a), normalize_ip_bucket(v6_b));
        assert_ne!(normalize_ip_bucket(v6_a), normalize_ip_bucket(v6_other));
    }

    #[test]
    fn bucket_enforces_rate_and_refills_evenly() {
        let clock = FakeClock::new();
        let limiter = RateLimiter::with_clock(2, &clock);
        assert_eq!(limiter.take("a"), Ok(()));
        assert_eq!(limiter.take("a"), Ok(()));
        // Capacity is 2/min => 1 token per 30s.
        assert_eq!(limiter.take("a"), Err(30));

        clock.advance(Duration::from_secs(15));
        assert_eq!(limiter.take("a"), Err(15));

        clock.advance(Duration::from_secs(15));
        assert_eq!(limiter.take("a"), Ok(()));
        assert_eq!(limiter.take("a"), Err(30));
    }

    #[test]
    fn full_buckets_are_evicted_past_ten_thousand() {
        let clock = FakeClock::new();
        let limiter = RateLimiter::with_clock(60, &clock);
        for key in 0..=MAX_BUCKETS {
            assert_eq!(limiter.take(key), Ok(()));
        }
        assert_eq!(limiter.len(), MAX_BUCKETS + 1);
        // After 10 seconds every bucket with 59/60 tokens has refilled to full (60/60).
        clock.advance(Duration::from_secs(10));
        assert_eq!(limiter.take(MAX_BUCKETS + 1), Ok(()));
        assert_eq!(limiter.len(), 1);
    }

    #[test]
    fn permits_do_not_queue_and_return_retry_after() {
        let permits = Permits::new(1, 2);
        let u1 = permits.try_upload().unwrap();
        assert_eq!(permits.try_upload().unwrap_err(), 5);
        drop(u1);
        assert!(permits.try_upload().is_ok());

        let s1 = permits.try_search().unwrap();
        let s2 = permits.try_search().unwrap();
        assert_eq!(permits.try_search().unwrap_err(), 1);
        drop(s1);
        drop(s2);
        assert!(permits.try_search().is_ok());
    }
}
