//! The OpenAPI document is committed as `apps/api/openapi.json`, so API
//! contract changes show up in code review. This test fails when the generated
//! document differs from the committed one.
//!
//! After an intended API change, regenerate it with:
//! `UPDATE_OPENAPI=1 cargo test -p dhabok-api --test openapi_snapshot`

use dhabok_api::openapi::ApiDoc;
use utoipa::OpenApi as _;

#[test]
fn committed_openapi_matches_the_code() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/openapi.json");
    let generated = ApiDoc::openapi()
        .to_pretty_json()
        .unwrap_or_else(|e| panic!("serialize: {e}"))
        + "\n";

    if std::env::var_os("UPDATE_OPENAPI").is_some() {
        std::fs::write(path, &generated).unwrap_or_else(|e| panic!("write {path}: {e}"));
        return;
    }

    let committed = std::fs::read_to_string(path)
        .unwrap_or_default()
        .replace("\r\n", "\n");
    assert!(
        committed == generated,
        "apps/api/openapi.json is out of date. Run: UPDATE_OPENAPI=1 cargo test -p dhabok-api --test openapi_snapshot"
    );
}
