// SPDX-License-Identifier: AGPL-3.0-only
//
// Encrypting the database at rest: only an administrator sees or changes it,
// a change waits for a restart the mutation asks for after answering, and
// asking for what it already is cancels one.

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};

use async_graphql::{Request, Variables};
use noflex_core::UserId;
use noflex_graphql::{
    NoflexSchema, SchemaContext, build_schema,
    database_encryption::{DatabaseEncryption, DatabaseEncryptionService},
};
use noflex_storage::RequestUser;
use serde_json::{Value, json};

const READ: &str = "{ databaseEncryption { encrypted pending lastError } }";
const SET: &str = "mutation($encrypted: Boolean!) { \
    setDatabaseEncryption(encrypted: $encrypted) { encrypted pending lastError } }";

/// The server's side, as `noflex-server` keeps it in its data folder.
struct Fake {
    encrypted: bool,
    pending: Mutex<Option<bool>>,
    restarts: AtomicUsize,
}

impl DatabaseEncryptionService for Fake {
    fn status(&self) -> std::io::Result<DatabaseEncryption> {
        Ok(DatabaseEncryption {
            encrypted: self.encrypted,
            pending: *self.pending.lock().expect("lock"),
            last_error: None,
        })
    }

    fn request(&self, encrypted: bool) -> std::io::Result<DatabaseEncryption> {
        *self.pending.lock().expect("lock") = (encrypted != self.encrypted).then_some(encrypted);
        self.status()
    }

    fn restart(&self) {
        self.restarts.fetch_add(1, Ordering::SeqCst);
    }
}

async fn run(schema: &NoflexSchema, query: &str, variables: Value, who: RequestUser) -> Value {
    let response = schema
        .execute(
            Request::new(query)
                .variables(Variables::from_json(variables))
                .data(who),
        )
        .await;
    assert!(response.errors.is_empty(), "{:?}", response.errors);
    response.data.into_json().expect("json")
}

#[tokio::test]
async fn only_an_administrator_changes_database_encryption_at_a_restart() {
    let fake = Arc::new(Fake {
        encrypted: false,
        pending: Mutex::new(None),
        restarts: AtomicUsize::new(0),
    });
    let schema = build_schema(SchemaContext {
        database_encryption: Some(fake.clone()),
        ..SchemaContext::default()
    });
    let admin = RequestUser {
        user_id: UserId::new(),
        is_admin: true,
    };
    let viewer = RequestUser {
        user_id: UserId::new(),
        is_admin: false,
    };

    for (query, variables) in [(READ, json!({})), (SET, json!({ "encrypted": true }))] {
        let refused = schema
            .execute(
                Request::new(query)
                    .variables(Variables::from_json(variables))
                    .data(viewer),
            )
            .await;
        assert!(!refused.errors.is_empty(), "a viewer is refused {query}");
    }
    assert_eq!(*fake.pending.lock().expect("lock"), None);
    assert_eq!(fake.restarts.load(Ordering::SeqCst), 0);

    assert_eq!(
        run(&schema, READ, json!({}), admin).await["databaseEncryption"],
        json!({ "encrypted": false, "pending": null, "lastError": null })
    );
    assert_eq!(
        run(&schema, SET, json!({ "encrypted": true }), admin).await["setDatabaseEncryption"],
        json!({ "encrypted": false, "pending": true, "lastError": null })
    );
    assert_eq!(fake.restarts.load(Ordering::SeqCst), 1, "a change restarts");

    assert_eq!(
        run(&schema, SET, json!({ "encrypted": false }), admin).await["setDatabaseEncryption"],
        json!({ "encrypted": false, "pending": null, "lastError": null }),
        "asking for what it is cancels the change"
    );
    assert_eq!(
        fake.restarts.load(Ordering::SeqCst),
        1,
        "and restarts nothing"
    );
}
