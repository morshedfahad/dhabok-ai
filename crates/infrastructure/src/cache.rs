//! Redis client. Redis holds only caches and wake-up signals; it is never the
//! source of truth for anything durable (ADR-005).

use async_trait::async_trait;

use crate::health::{CheckError, DependencyCheck};

/// Readiness check for Redis.
pub struct RedisCheck {
    client: redis::Client,
}

impl RedisCheck {
    /// # Errors
    /// Returns an error if the Redis URL is malformed.
    pub fn new(redis_url: &str) -> Result<Self, redis::RedisError> {
        Ok(Self {
            client: redis::Client::open(redis_url)?,
        })
    }
}

#[async_trait]
impl DependencyCheck for RedisCheck {
    fn name(&self) -> &'static str {
        "redis"
    }

    async fn check(&self) -> Result<(), CheckError> {
        let mut conn = self
            .client
            .get_multiplexed_async_connection()
            .await
            .map_err(|_| CheckError("connection error".into()))?;
        let pong: String = redis::cmd("PING")
            .query_async(&mut conn)
            .await
            .map_err(|_| CheckError("PING failed".into()))?;
        if pong == "PONG" {
            Ok(())
        } else {
            Err(CheckError("unexpected PING reply".into()))
        }
    }
}
