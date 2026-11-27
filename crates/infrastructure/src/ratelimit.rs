//! Rate limiting with fixed-window counters (threat AUTH-1, AUTH-10).
//!
//! Counters are ephemeral, so Redis is an acceptable home for them (ADR-005
//! only rules Redis out for durable state). Callers decide what happens when
//! the limiter itself is unavailable; the auth endpoints fail closed.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;

/// Outcome of counting one request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RateDecision {
    pub allowed: bool,
    /// How long until the current window resets.
    pub retry_after: Duration,
}

#[derive(Debug, thiserror::Error)]
#[error("rate limiter unavailable")]
pub struct RateLimitError;

/// Counts requests per key within fixed windows.
#[async_trait]
pub trait RateLimiter: Send + Sync {
    /// Counts one request for `key` and says whether it is within `limit`
    /// requests per `window`.
    async fn hit(
        &self,
        key: &str,
        limit: u32,
        window: Duration,
    ) -> Result<RateDecision, RateLimitError>;
}

fn window_bounds(window: Duration) -> (u64, Duration) {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let size = window.as_secs().max(1);
    let start = now - now % size;
    (start, Duration::from_secs(start + size - now))
}

/// Redis-backed limiter.
pub struct RedisRateLimiter {
    client: redis::Client,
}

impl RedisRateLimiter {
    /// # Errors
    /// Returns an error if the Redis URL is malformed.
    pub fn new(redis_url: &str) -> Result<Self, redis::RedisError> {
        Ok(Self {
            client: redis::Client::open(redis_url)?,
        })
    }
}

#[async_trait]
impl RateLimiter for RedisRateLimiter {
    async fn hit(
        &self,
        key: &str,
        limit: u32,
        window: Duration,
    ) -> Result<RateDecision, RateLimitError> {
        let (start, retry_after) = window_bounds(window);
        let redis_key = format!("rl:{key}:{start}");
        let mut conn = self
            .client
            .get_multiplexed_async_connection()
            .await
            .map_err(|_| RateLimitError)?;
        // INCR and EXPIRE in one atomic transaction.
        let (count, _): (u64, i64) = redis::pipe()
            .atomic()
            .incr(&redis_key, 1)
            .expire(
                &redis_key,
                i64::try_from(window.as_secs() + 1).unwrap_or(i64::MAX),
            )
            .query_async(&mut conn)
            .await
            .map_err(|_| RateLimitError)?;
        Ok(RateDecision {
            allowed: count <= u64::from(limit),
            retry_after,
        })
    }
}

/// In-process limiter for tests and single-process tools. Not shared between
/// API instances, so production uses `RedisRateLimiter`.
#[derive(Default)]
pub struct MemoryRateLimiter {
    counts: Mutex<HashMap<String, u64>>,
}

#[async_trait]
impl RateLimiter for MemoryRateLimiter {
    async fn hit(
        &self,
        key: &str,
        limit: u32,
        window: Duration,
    ) -> Result<RateDecision, RateLimitError> {
        let (start, retry_after) = window_bounds(window);
        let mut counts = self.counts.lock().map_err(|_| RateLimitError)?;
        let count = counts.entry(format!("{key}:{start}")).or_insert(0);
        *count += 1;
        Ok(RateDecision {
            allowed: *count <= u64::from(limit),
            retry_after,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn memory_limiter_blocks_after_the_limit() {
        let limiter = MemoryRateLimiter::default();
        let window = Duration::from_secs(3600);
        for _ in 0..3 {
            assert!(limiter.hit("k", 3, window).await.is_ok_and(|d| d.allowed));
        }
        let blocked = limiter.hit("k", 3, window).await;
        assert!(blocked.is_ok_and(|d| !d.allowed && d.retry_after <= window));
        // Other keys are independent.
        assert!(
            limiter
                .hit("other", 3, window)
                .await
                .is_ok_and(|d| d.allowed)
        );
    }
}
