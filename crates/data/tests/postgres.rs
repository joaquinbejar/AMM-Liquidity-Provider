//! Tests against a real PostgreSQL. They need `TEST_DATABASE_URL`, with
//! permission to create databases, and do nothing without it.

use chrono::{TimeDelta, Utc};
use clmm_lp_data::prelude::*;
use rust_decimal::Decimal;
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
        pnl_start: None,
        pnl_scope: None,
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
    assert_eq!(applied, 5);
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
        state: serde_json::json!({"step": "close", "cost_usd": "0.25"}),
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
    record.state = serde_json::json!({"step": "finished", "cost_usd": "1.5"});
    assert!(repository.update(&record).await.unwrap());
    assert!(!repository.update(&record).await.unwrap());

    assert_eq!(
        repository.find(record.id).await.unwrap(),
        Some(record.state)
    );
    assert!(repository.rebalanced_at("new").await.unwrap().is_some());
    assert!(repository.rebalanced_at("old").await.unwrap().is_none());
    // Operations of older versions have no cost
    let mut old = operation(None);
    old.state = serde_json::json!({});
    assert!(repository.insert(&old).await.unwrap());
    assert_eq!(
        repository.totals("pool").await.unwrap(),
        (1, 15_000, Decimal::TWO)
    );
    assert_eq!(
        repository.totals("other").await.unwrap(),
        (0, 0, Decimal::ZERO)
    );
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

#[tokio::test]
async fn results_are_added_once() {
    let Some(db) = database().await else { return };
    db.migrate().await.unwrap();
    let repository = db.baselines();
    let now = Utc::now();
    let add = async |position: &str, pool: &str, hours, value: i32| {
        let period = (now, now + TimeDelta::hours(hours));
        let result = serde_json::json!(value);
        repository
            .insert_result(position, pool, period, &result)
            .await
            .unwrap();
    };

    add("a", "pool", 1, 1).await;
    add("a", "pool", 9, 2).await;
    add("b", "pool", 2, 3).await;
    add("c", "other", 3, 4).await;

    assert_eq!(repository.find_results("pool").await.unwrap(), [3, 1]);
}

#[tokio::test]
async fn the_starting_pnl_lasts_until_the_next_start() {
    let Some(db) = database().await else { return };
    db.migrate().await.unwrap();
    let repository = db.strategies();
    let mut record = strategy("pool-1");
    repository.insert(&record).await.unwrap();
    repository.set_active(record.id, true).await.unwrap();
    let current = async || repository.find(record.id).await.unwrap().unwrap();
    let start = async |pnl: i64| {
        let version = current().await.updated_at;
        let saved = repository
            .start_pnl(record.id, version, "wallet", pnl.into())
            .await;
        saved.unwrap().unwrap()
    };

    assert_eq!(start(-5).await, Decimal::from(-5));
    assert_eq!(start(7).await, Decimal::from(-5));
    // An executor of an older version does not write
    let old = repository.start_pnl(record.id, record.updated_at, "wallet", Decimal::ONE);
    assert_eq!(old.await.unwrap(), None);

    // What a simulation lost does not count for real
    let version = current().await.updated_at;
    for (scope, pnl) in [("dry run", 3), ("wallet", -5)] {
        let pnl = Decimal::from(pnl);
        let saved = repository.start_pnl(record.id, version, scope, pnl).await;
        assert_eq!(saved.unwrap(), Some(pnl));
    }

    // Other limits do not change it, but other positions do
    record.config = serde_json::json!({"dry_run": true, "max": 1});
    repository.update(&record).await.unwrap();
    assert_eq!(current().await.pnl_start, Some(Decimal::from(-5)));
    record.config = serde_json::json!({"dry_run": false});
    repository.update(&record).await.unwrap();
    assert_eq!(current().await.pnl_start, None);

    assert_eq!(start(7).await, Decimal::from(7));
    repository.set_active(record.id, false).await.unwrap();
    assert_eq!(current().await.pnl_start, Some(Decimal::from(7)));
    repository.set_active(record.id, true).await.unwrap();
    assert_eq!(current().await.pnl_start, None);
}

#[tokio::test]
async fn decisions_are_replaced_and_deleted_with_their_strategy() {
    let Some(db) = database().await else { return };
    db.migrate().await.unwrap();
    let record = strategy("pool-1");
    db.strategies().insert(&record).await.unwrap();
    let repository = db.decisions();
    let (first, second, now) = (Uuid::new_v4(), Uuid::new_v4(), Utc::now());

    for (id, days, value) in [
        (first, 100, 0),
        (first, 2, 1),
        (second, 1, 2),
        (first, 0, 3),
    ] {
        let time = now - TimeDelta::days(days);
        let value = serde_json::json!(value);
        repository.save(id, record.id, time, &value).await.unwrap();
    }
    assert_eq!(repository.find_recent(record.id, 9).await.unwrap(), [3, 2]);
    assert_eq!(repository.find_recent(record.id, 1).await.unwrap(), [3]);

    db.strategies().delete(record.id).await.unwrap();
    assert!(
        repository
            .find_recent(record.id, 9)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn liquidity_is_kept_once_per_hour() {
    let Some(db) = database().await else { return };
    db.migrate().await.unwrap();
    let repository = db.liquidity();
    let hour = "2026-01-02T03:00:00Z"
        .parse::<chrono::DateTime<Utc>>()
        .unwrap();

    for (minutes, liquidity) in [(5, u128::MAX), (50, 2), (65, 3), (500, 4)] {
        let time = hour + TimeDelta::minutes(minutes);
        repository.insert("pool", time, liquidity).await.unwrap();
    }

    let end = hour + TimeDelta::hours(2);
    assert_eq!(
        repository.find("pool", hour, end).await.unwrap(),
        [(hour, u128::MAX), (hour + TimeDelta::hours(1), 3)]
    );
}
