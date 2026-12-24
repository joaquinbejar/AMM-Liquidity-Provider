//! Tests against a real PostgreSQL. They need `TEST_DATABASE_URL`, with
//! permission to create databases, and do nothing without it.

use chrono::Utc;
use clmm_lp_data::prelude::*;
use sqlx::{Connection, PgConnection};
use uuid::Uuid;

/// Creates an empty database, so tests can run in parallel.
async fn database() -> Option<Database> {
    let Ok(url) = std::env::var("TEST_DATABASE_URL") else {
        eprintln!("TEST_DATABASE_URL is not set: skipped");
        return None;
    };
    let name = format!("test_{}", Uuid::new_v4().simple());
    let mut admin = PgConnection::connect(&url).await.unwrap();
    sqlx::query(sqlx::AssertSqlSafe(format!("CREATE DATABASE {name}")))
        .execute(&mut admin)
        .await
        .unwrap();
    let (server, _) = url.rsplit_once('/').unwrap();
    Some(
        Database::connect(&format!("{server}/{name}"))
            .await
            .unwrap(),
    )
}

fn strategy(pool: &str) -> StrategyRecord {
    StrategyRecord {
        id: Uuid::new_v4(),
        name: "Test".to_string(),
        description: None,
        strategy_type: "threshold".to_string(),
        pool_address: pool.to_string(),
        config: serde_json::json!({"dry_run": true}),
        is_active: false,
        created_at: Utc::now(),
        updated_at: Utc::now(),
    }
}

#[tokio::test]
async fn migrations_run_once_and_on_old_databases() {
    let Some(db) = database().await else { return };

    // What `db init` did before migrations were recorded
    sqlx::raw_sql(include_str!("../migrations/001_initial_schema.sql"))
        .execute(db.pool())
        .await
        .unwrap();

    db.migrate().await.unwrap();
    db.migrate().await.unwrap();

    let applied: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM _sqlx_migrations")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(applied, 4);
}

#[tokio::test]
async fn strategies_are_stored() {
    let Some(db) = database().await else { return };
    db.migrate().await.unwrap();
    let repository = db.strategies();
    let mut record = strategy("pool-1");

    repository.insert(&record).await.unwrap();
    record.name = "Renamed".to_string();
    assert!(repository.update(&record).await.unwrap());
    assert!(repository.set_active(record.id, true).await.unwrap());
    assert!(!repository.set_active(record.id, true).await.unwrap());

    let stored = repository.find(record.id).await.unwrap().unwrap();
    assert_eq!(stored.name, "Renamed");
    assert!(stored.is_active);
    assert_eq!(stored.config, record.config);

    assert!(repository.delete(record.id).await.unwrap());
    assert!(!repository.delete(record.id).await.unwrap());
    assert!(repository.find_all().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_pool_has_one_active_strategy() {
    let Some(db) = database().await else { return };
    db.migrate().await.unwrap();
    let repository = db.strategies();
    let (first, second, other) = (strategy("pool-1"), strategy("pool-1"), strategy("pool-2"));
    for record in [&first, &second, &other] {
        repository.insert(record).await.unwrap();
    }

    repository.set_active(first.id, true).await.unwrap();
    repository.set_active(other.id, true).await.unwrap();
    let error = repository.set_active(second.id, true).await.unwrap_err();

    assert!(error.as_database_error().unwrap().is_unique_violation());
}

#[tokio::test]
async fn only_one_leader_at_a_time() {
    let Some(db) = database().await else { return };

    let mut leader = LeaderLock::try_acquire(&db).await.unwrap().unwrap();
    assert!(leader.is_held().await);
    assert!(LeaderLock::try_acquire(&db).await.unwrap().is_none());

    leader.release().await.unwrap();
    // The server may take a moment to end the session
    let mut next = None;
    for _ in 0..50 {
        next = LeaderLock::try_acquire(&db).await.unwrap();
        if next.is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(next.is_some());
}

fn operation(position: Option<&str>) -> OperationRecord {
    OperationRecord {
        id: Uuid::new_v4(),
        kind: "rebalance".to_string(),
        status: "running".to_string(),
        pool_address: "pool".to_string(),
        position_address: position.map(String::from),
        new_position_address: None,
        fee_lamports: 0,
        version: 0,
        state: serde_json::json!({"step": "close"}),
        created_at: Utc::now(),
        updated_at: Utc::now(),
    }
}

#[tokio::test]
async fn operations_have_one_writer() {
    let Some(db) = database().await else { return };
    db.migrate().await.unwrap();
    let repository = db.operations();
    let mut record = operation(Some("old"));

    assert!(repository.insert(&record).await.unwrap());
    assert!(!repository.insert(&record).await.unwrap());
    assert!(!repository.insert(&operation(Some("old"))).await.unwrap());
    // New positions have no address yet
    assert!(repository.insert(&operation(None)).await.unwrap());
    assert!(repository.insert(&operation(None)).await.unwrap());
    assert_eq!(repository.find_running().await.unwrap().len(), 3);

    record.version = 1;
    record.status = "done".to_string();
    record.new_position_address = Some("new".to_string());
    record.fee_lamports = 15_000;
    record.state = serde_json::json!({"step": "finished"});
    assert!(repository.update(&record).await.unwrap());
    assert!(!repository.update(&record).await.unwrap());

    assert_eq!(
        repository.find(record.id).await.unwrap(),
        Some(record.state)
    );
    assert!(repository.rebalanced_at("new").await.unwrap().is_some());
    assert!(repository.rebalanced_at("old").await.unwrap().is_none());
    assert_eq!(repository.totals("pool").await.unwrap(), (1, 15_000));
    assert_eq!(repository.totals("other").await.unwrap(), (0, 0));
    assert_eq!(repository.find_recent(2).await.unwrap().len(), 2);
    assert!(repository.insert(&operation(Some("old"))).await.unwrap());
}

#[tokio::test]
async fn baselines_are_replaced() {
    let Some(db) = database().await else { return };
    db.migrate().await.unwrap();
    let repository = db.baselines();

    for value in [1, 2] {
        repository
            .save("position", &serde_json::json!({ "value": value }))
            .await
            .unwrap();
    }
    assert_eq!(
        repository.find_all().await.unwrap(),
        [("position".to_string(), serde_json::json!({ "value": 2 }))]
    );

    repository.delete("position").await.unwrap();
    assert!(repository.find_all().await.unwrap().is_empty());
}
