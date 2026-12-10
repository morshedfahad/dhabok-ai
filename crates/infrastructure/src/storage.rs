//! S3-compatible object storage (ADR-007).
//!
//! Buckets are private. Clients only ever receive short-lived presigned URLs,
//! issued after a server-side authorization check. Object keys are generated
//! by the server and never contain user-supplied file names (threat FILE-3).

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use bytes::Bytes;
use object_store::aws::{AmazonS3, AmazonS3Builder};
use object_store::path::Path;
use object_store::signer::Signer;
use object_store::{
    Attribute, Attributes, ObjectStore as _, ObjectStoreExt as _, PutOptions, PutPayload,
};
use uuid::Uuid;

use crate::health::{CheckError, DependencyCheck};

/// The longest lifetime allowed for a presigned URL.
pub const MAX_PRESIGN_TTL: Duration = Duration::from_secs(15 * 60);

/// Errors from object storage. Messages never contain credentials or URLs.
#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("object not found")]
    NotFound,
    #[error("invalid object key: {0}")]
    InvalidKey(&'static str),
    #[error("presigned URL lifetime exceeds the maximum")]
    TtlTooLong,
    #[error("storage backend error")]
    Backend(#[source] object_store::Error),
}

impl From<object_store::Error> for StorageError {
    fn from(err: object_store::Error) -> Self {
        match err {
            object_store::Error::NotFound { .. } => Self::NotFound,
            other => Self::Backend(other),
        }
    }
}

/// A server-generated object key with a tenant or platform prefix.
///
/// Layout: `tenants/{tenant_id}/workspaces/{workspace_id}/{purpose}/{object_id}`
/// or `platform/{purpose}/{object_id}`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjectKey(String);

impl ObjectKey {
    /// A key for an object owned by a workspace.
    ///
    /// # Errors
    /// Returns an error if `purpose` isn't a short lowercase slug.
    pub fn workspace(
        tenant_id: Uuid,
        workspace_id: Uuid,
        purpose: &str,
        object_id: Uuid,
    ) -> Result<Self, StorageError> {
        validate_purpose(purpose)?;
        Ok(Self(format!(
            "tenants/{tenant_id}/workspaces/{workspace_id}/{purpose}/{object_id}"
        )))
    }

    /// A key for an object owned by an organization as a whole.
    ///
    /// # Errors
    /// Returns an error if `purpose` isn't a short lowercase slug.
    pub fn tenant(tenant_id: Uuid, purpose: &str, object_id: Uuid) -> Result<Self, StorageError> {
        validate_purpose(purpose)?;
        Ok(Self(format!("tenants/{tenant_id}/{purpose}/{object_id}")))
    }

    /// A key for a platform-level object that no tenant owns.
    ///
    /// # Errors
    /// Returns an error if `purpose` isn't a short lowercase slug.
    pub fn platform(purpose: &str, object_id: Uuid) -> Result<Self, StorageError> {
        validate_purpose(purpose)?;
        Ok(Self(format!("platform/{purpose}/{object_id}")))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    fn path(&self) -> Path {
        Path::from(self.0.as_str())
    }
}

impl fmt::Display for ObjectKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

fn validate_purpose(purpose: &str) -> Result<(), StorageError> {
    let ok = !purpose.is_empty()
        && purpose.len() <= 40
        && purpose
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if ok {
        Ok(())
    } else {
        Err(StorageError::InvalidKey("purpose must be a lowercase slug"))
    }
}

/// Metadata about a stored object.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjectInfo {
    pub size: u64,
    pub e_tag: Option<String>,
}

/// The storage interface the application depends on.
#[async_trait]
pub trait ObjectStore: Send + Sync {
    async fn put(
        &self,
        key: &ObjectKey,
        body: Bytes,
        content_type: &str,
    ) -> Result<(), StorageError>;
    async fn get(&self, key: &ObjectKey) -> Result<Bytes, StorageError>;
    async fn head(&self, key: &ObjectKey) -> Result<Option<ObjectInfo>, StorageError>;
    async fn delete(&self, key: &ObjectKey) -> Result<(), StorageError>;
    async fn presign_get(&self, key: &ObjectKey, ttl: Duration) -> Result<String, StorageError>;
    async fn presign_put(&self, key: &ObjectKey, ttl: Duration) -> Result<String, StorageError>;
}

/// Connection settings for an S3-compatible service.
#[derive(Clone)]
pub struct S3Config {
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub access_key_id: String,
    pub secret_access_key: String,
    /// Allow plain HTTP. Only for local development.
    pub allow_http: bool,
}

impl fmt::Debug for S3Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("S3Config")
            .field("endpoint", &self.endpoint)
            .field("region", &self.region)
            .field("bucket", &self.bucket)
            .field("access_key_id", &"[redacted]")
            .field("secret_access_key", &"[redacted]")
            .field("allow_http", &self.allow_http)
            .finish()
    }
}

/// `ObjectStore` backed by any S3-compatible service (SeaweedFS locally).
#[derive(Clone)]
pub struct S3ObjectStore {
    inner: Arc<AmazonS3>,
}

impl S3ObjectStore {
    /// # Errors
    /// Returns an error if the configuration is invalid.
    pub fn new(config: &S3Config) -> Result<Self, StorageError> {
        let inner = AmazonS3Builder::new()
            .with_endpoint(&config.endpoint)
            .with_region(&config.region)
            .with_bucket_name(&config.bucket)
            .with_access_key_id(&config.access_key_id)
            .with_secret_access_key(&config.secret_access_key)
            .with_allow_http(config.allow_http)
            .with_virtual_hosted_style_request(false)
            .build()?;
        Ok(Self {
            inner: Arc::new(inner),
        })
    }

    async fn presign(
        &self,
        method: http::Method,
        key: &ObjectKey,
        ttl: Duration,
    ) -> Result<String, StorageError> {
        if ttl > MAX_PRESIGN_TTL {
            return Err(StorageError::TtlTooLong);
        }
        let url = self.inner.signed_url(method, &key.path(), ttl).await?;
        Ok(url.to_string())
    }
}

#[async_trait]
impl ObjectStore for S3ObjectStore {
    async fn put(
        &self,
        key: &ObjectKey,
        body: Bytes,
        content_type: &str,
    ) -> Result<(), StorageError> {
        let mut attributes = Attributes::new();
        attributes.insert(Attribute::ContentType, content_type.to_owned().into());
        let opts = PutOptions {
            attributes,
            ..PutOptions::default()
        };
        self.inner
            .put_opts(&key.path(), PutPayload::from(body), opts)
            .await?;
        Ok(())
    }

    async fn get(&self, key: &ObjectKey) -> Result<Bytes, StorageError> {
        Ok(self.inner.get(&key.path()).await?.bytes().await?)
    }

    async fn head(&self, key: &ObjectKey) -> Result<Option<ObjectInfo>, StorageError> {
        match self.inner.head(&key.path()).await {
            Ok(meta) => Ok(Some(ObjectInfo {
                size: meta.size,
                e_tag: meta.e_tag,
            })),
            Err(object_store::Error::NotFound { .. }) => Ok(None),
            Err(other) => Err(StorageError::Backend(other)),
        }
    }

    async fn delete(&self, key: &ObjectKey) -> Result<(), StorageError> {
        match self.inner.delete(&key.path()).await {
            Ok(()) | Err(object_store::Error::NotFound { .. }) => Ok(()),
            Err(other) => Err(StorageError::Backend(other)),
        }
    }

    async fn presign_get(&self, key: &ObjectKey, ttl: Duration) -> Result<String, StorageError> {
        self.presign(http::Method::GET, key, ttl).await
    }

    async fn presign_put(&self, key: &ObjectKey, ttl: Duration) -> Result<String, StorageError> {
        self.presign(http::Method::PUT, key, ttl).await
    }
}

/// An in-memory store for tests and local tools. Not for production: it
/// keeps everything in the process and presigned URLs go nowhere.
#[derive(Clone, Default)]
pub struct MemoryObjectStore {
    objects: Arc<std::sync::Mutex<std::collections::HashMap<String, Bytes>>>,
}

impl MemoryObjectStore {
    fn objects(&self) -> std::sync::MutexGuard<'_, std::collections::HashMap<String, Bytes>> {
        self.objects
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// How many objects it holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.objects().len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[async_trait]
impl ObjectStore for MemoryObjectStore {
    async fn put(&self, key: &ObjectKey, body: Bytes, _: &str) -> Result<(), StorageError> {
        self.objects().insert(key.0.clone(), body);
        Ok(())
    }

    async fn get(&self, key: &ObjectKey) -> Result<Bytes, StorageError> {
        self.objects()
            .get(&key.0)
            .cloned()
            .ok_or(StorageError::NotFound)
    }

    async fn head(&self, key: &ObjectKey) -> Result<Option<ObjectInfo>, StorageError> {
        Ok(self.objects().get(&key.0).map(|b| ObjectInfo {
            size: b.len() as u64,
            e_tag: None,
        }))
    }

    async fn delete(&self, key: &ObjectKey) -> Result<(), StorageError> {
        self.objects().remove(&key.0);
        Ok(())
    }

    async fn presign_get(&self, key: &ObjectKey, _: Duration) -> Result<String, StorageError> {
        Ok(format!("memory:///{}", key.0))
    }

    async fn presign_put(&self, key: &ObjectKey, _: Duration) -> Result<String, StorageError> {
        Ok(format!("memory:///{}", key.0))
    }
}

/// Readiness check: a HEAD on a key that never exists. "Not found" proves the
/// bucket is reachable and the credentials work.
pub struct StorageCheck {
    store: S3ObjectStore,
}

impl StorageCheck {
    #[must_use]
    pub fn new(store: S3ObjectStore) -> Self {
        Self { store }
    }
}

#[async_trait]
impl DependencyCheck for StorageCheck {
    fn name(&self) -> &'static str {
        "object_storage"
    }

    async fn check(&self) -> Result<(), CheckError> {
        let probe = Path::from("platform/health/probe");
        match self.store.inner.head(&probe).await {
            Ok(_) | Err(object_store::Error::NotFound { .. }) => Ok(()),
            Err(_) => Err(CheckError("bucket unreachable".into())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_keys_use_the_tenant_prefix() {
        let t = Uuid::nil();
        let key = ObjectKey::workspace(t, t, "uploads", t).ok();
        assert_eq!(
            key.map(|k| k.0),
            Some(format!("tenants/{t}/workspaces/{t}/uploads/{t}"))
        );
    }

    #[test]
    fn purpose_rejects_path_tricks() {
        let id = Uuid::nil();
        for bad in ["", "../etc", "Uploads", "a/b", "a b", &"x".repeat(41)] {
            assert!(ObjectKey::platform(bad, id).is_err(), "accepted {bad:?}");
        }
    }

    #[test]
    fn debug_output_hides_credentials() {
        let cfg = S3Config {
            endpoint: "http://localhost:8333".into(),
            region: "us-east-1".into(),
            bucket: "b".into(),
            access_key_id: "AKIDSECRET".into(),
            secret_access_key: "SUPERSECRET".into(),
            allow_http: true,
        };
        let out = format!("{cfg:?}");
        assert!(!out.contains("AKIDSECRET") && !out.contains("SUPERSECRET"));
    }
}
