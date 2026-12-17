//! Entry 62: a `tenant_scoped` model takes `tenant_id: TenantId`.
//!
//! Each basin authority is a tenant. A reading saved under one authority
//! carries its typed id, and another authority does not see it.

use autumn_web::config::DatabaseConfig;
use autumn_web::db::{RuntimeConnection, create_pool};
use autumn_web::tenancy::{TenantId, with_tenant};
use diesel_async::RunQueryDsl as _;
use diesel_async::pooled_connection::deadpool::Pool;

mod schema {
    diesel::table! {
        authority_readings (id) {
            id -> Int8,
            station -> Text,
            stage_cm -> Int8,
            tenant_id -> Text,
        }
    }
}

/// The model and repository. A private module, so the generated items need
/// no docs.
mod authority {
    use autumn_web::tenancy::TenantId;

    #[allow(unused_imports, reason = "the model macro reads the table from scope")]
    use super::schema::authority_readings;

    /// A gauge reading that belongs to one basin authority.
    #[autumn_web::model(table = "authority_readings")]
    pub struct AuthorityReading {
        /// Row id.
        #[id]
        pub id: i64,
        /// The station slug.
        pub station: String,
        /// The stage, in centimetres.
        pub stage_cm: i64,
        /// The authority. The repository stamps it from the tenant scope.
        #[default]
        pub tenant_id: TenantId,
    }

    /// The readings of the current authority.
    #[autumn_web::repository(AuthorityReading, table = "authority_readings", tenant_scoped)]
    pub trait AuthorityReadingRepository {}
}

use authority::{
    AuthorityReadingRepository as _, NewAuthorityReading, PgAuthorityReadingRepository,
};

async fn pool(name: &str) -> Pool<RuntimeConnection> {
    let config = DatabaseConfig {
        url: Some(format!("sqlite://file:{name}?mode=memory&cache=shared")),
        primary_pool_size: Some(1),
        ..Default::default()
    };
    let pool: Pool<RuntimeConnection> = create_pool(&config)
        .expect("sqlite pool")
        .expect("a url is set");
    let mut conn = pool.get().await.expect("checkout");
    diesel::sql_query(
        "CREATE TABLE authority_readings (id INTEGER PRIMARY KEY AUTOINCREMENT, \
         station TEXT NOT NULL, stage_cm INTEGER NOT NULL, tenant_id TEXT NOT NULL)",
    )
    .execute(&mut *conn)
    .await
    .expect("create table");
    drop(conn);
    pool
}

fn reading(station: &str, stage_cm: i64) -> NewAuthorityReading {
    NewAuthorityReading {
        station: station.to_owned(),
        stage_cm,
    }
}

#[tokio::test]
async fn a_reading_is_stamped_with_the_typed_tenant_and_hidden_from_others() {
    let repo = PgAuthorityReadingRepository::with_pool_untracked(pool("tenant_stamp").await);
    let saved = with_tenant("upper-basin", repo.save(&reading("upper-ford", 120)))
        .await
        .expect("save");
    assert_eq!(saved.tenant_id, TenantId::new("upper-basin"));
    assert_eq!(saved.tenant_id.as_str(), "upper-basin");

    let found = with_tenant("upper-basin", repo.find_by_id(saved.id))
        .await
        .expect("find")
        .expect("the owner sees its reading");
    assert_eq!(found.tenant_id, "upper-basin");

    let hidden = with_tenant("lower-basin", repo.find_by_id(saved.id))
        .await
        .expect("find");
    assert!(hidden.is_none(), "another authority must not see it");
    let counted = with_tenant("lower-basin", repo.count())
        .await
        .expect("count");
    assert_eq!(counted, 0);
}

#[tokio::test]
async fn the_current_tenant_id_is_typed_inside_the_scope_only() {
    let inside = with_tenant("upper-basin", async { TenantId::current() }).await;
    assert_eq!(inside, Some(TenantId::new("upper-basin")));
    assert_eq!(TenantId::current(), None);
}

#[tokio::test]
async fn a_save_outside_any_tenant_scope_is_refused() {
    let repo = PgAuthorityReadingRepository::with_pool_untracked(pool("tenant_none").await);
    let outside = repo.save(&reading("upper-ford", 1)).await;
    assert!(outside.is_err(), "{outside:?}");
    let left = with_tenant("upper-basin", repo.count())
        .await
        .expect("count");
    assert_eq!(left, 0);
}
