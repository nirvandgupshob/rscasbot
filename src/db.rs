use crate::models::{ShopItem, Storage, UserData};
use chrono::{Local, NaiveDate};
use dashmap::DashMap;
use sqlx::sqlite::{SqlitePool, SqlitePoolOptions};
use sqlx::Row;
use std::sync::Arc;

pub async fn init_db() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(5)
        .connect("sqlite://casino.db?mode=rwc")
        .await
        .expect("unable to open/create casino.db");

    sqlx::query(
        "CREATE TABLE IF NOT EXISTS users (
            chat_id     INTEGER NOT NULL,
            user_id     INTEGER NOT NULL,
            manuly      INTEGER NOT NULL DEFAULT 0,
            last_daily  TEXT,
            username    TEXT,
            first_name  TEXT NOT NULL DEFAULT '',
            title       TEXT,
            is_admin    BOOLEAN NOT NULL DEFAULT 0,
            coef        REAL NOT NULL DEFAULT 1.0,
            updated_at  TEXT NOT NULL,
            PRIMARY KEY (chat_id, user_id)
        )",
    )
    .execute(&pool)
    .await
    .expect("unable to create table users");

    sqlx::query(
        "CREATE TABLE IF NOT EXISTS shop_items (
        lot_id INTEGER PRIMARY KEY,
        name TEXT NOT NULL,
        price INTEGER NOT NULL,
        is_unique BOOLEAN NOT NULL DEFAULT 0
        )",
    )
    .execute(&pool)
    .await
    .expect("unable to create table shop_items");

    sqlx::query(
        "CREATE TABLE IF NOT EXISTS unique_titles (
            chat_id     INTEGER NOT NULL,
            lot_id      INTEGER NOT NULL,
            user_id     INTEGER NOT NULL,
            PRIMARY KEY (chat_id, lot_id)
        )",
    )
    .execute(&pool)
    .await
    .expect("unable to create table unique_titles");

    pool
}

pub async fn load_storage(pool: &SqlitePool) -> Storage {
    let storage: Storage = Arc::new(DashMap::new());

    let rows = sqlx::query(
        "SELECT chat_id, user_id, manuly, last_daily, username, first_name, title, is_admin, coef FROM users",
    )
    .fetch_all(pool)
    .await
    .expect("unable to read users on start");

    for row in rows {
        let chat_id: i64 = row.get("chat_id");
        let user_id: i64 = row.get("user_id");
        let last_daily: Option<String> = row.get("last_daily");
        let data = UserData {
            manuly: row.get("manuly"),
            last_daily: last_daily.and_then(|s| NaiveDate::parse_from_str(&s, "%Y-%m-%d").ok()),
            username: row.get("username"),
            first_name: row.get("first_name"),
            title: row.get("title"),
            is_admin: row.get("is_admin"),
            coef: row.get("coef"),
            dirty: false,
        };
        storage.insert((chat_id, user_id), data);
    }
    log::info!("Loaded {} records from the DB", storage.len());
    storage
}

pub async fn persist(pool: &SqlitePool, chat_id: i64, user_id: i64, data: &UserData) {
    let last_daily = data.last_daily.map(|d| d.format("%Y-%m-%d").to_string());
    let now = Local::now().to_rfc3339();

    let res = sqlx::query(
        "INSERT INTO users (chat_id, user_id, manuly, last_daily, username, first_name, title, is_admin, coef, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
         ON CONFLICT(chat_id, user_id) DO UPDATE SET
            manuly = excluded.manuly,
            last_daily = excluded.last_daily,
            username = excluded.username,
            first_name = excluded.first_name,
            title = excluded.title,
            is_admin = excluded.is_admin,
            coef = excluded.coef,
            updated_at = excluded.updated_at",
    )
    .bind(chat_id)
    .bind(user_id)
    .bind(data.manuly)
    .bind(last_daily)
    .bind(&data.username)
    .bind(&data.first_name)
    .bind(&data.title)
    .bind(data.is_admin)
    .bind(data.coef)
    .bind(now)
    .execute(pool)
    .await;

    if let Err(e) = res {
        log::warn!("persist failed for ({chat_id}, {user_id}): {e}");
    }
}
pub async fn is_unique_taken(pool: &SqlitePool, chat_id: i64, lot_id: i32) -> bool {
    let row = sqlx::query("SELECT 1 FROM unique_titles WHERE chat_id = ?1 AND lot_id = ?2")
        .bind(chat_id)
        .bind(lot_id)
        .fetch_optional(pool)
        .await;

    matches!(row, Ok(Some(_)))
}

pub async fn occupy_unique_title(pool: &SqlitePool, chat_id: i64, lot_id: i32, user_id: i64) {
    let _ = sqlx::query(
        "INSERT OR REPLACE INTO unique_titles (chat_id, lot_id, user_id) VALUES (?1, ?2, ?3)",
    )
    .bind(chat_id)
    .bind(lot_id)
    .bind(user_id)
    .execute(pool)
    .await;
}

pub async fn get_shop_items(pool: &SqlitePool) -> Vec<ShopItem> {
    let rows = sqlx::query("SELECT lot_id, name, price, is_unique FROM shop_items")
        .fetch_all(pool)
        .await
        .unwrap_or_default();

    rows.into_iter()
        .map(|row| ShopItem {
            lot_id: row.get("lot_id"),
            name: row.get::<String, _>("name"),
            price: row.get("price"),
            is_unique: row.get("is_unique"),
        })
        .collect()
}

pub async fn get_shop_item_by_id(pool: &SqlitePool, lot_id: i32) -> Option<ShopItem> {
    let row =
        sqlx::query("SELECT lot_id, name, price, is_unique FROM shop_items WHERE lot_id = ?1")
            .bind(lot_id)
            .fetch_optional(pool)
            .await
            .ok()?;

    row.map(|r| ShopItem {
        lot_id: r.get("lot_id"),
        name: r.get::<String, _>("name"),
        price: r.get("price"),
        is_unique: r.get("is_unique"),
    })
}
pub async fn user_has_unique_title(pool: &SqlitePool, chat_id: i64, user_id: i64) -> bool {
    let result: Result<Option<i64>, _> = sqlx::query_scalar(
        "SELECT 1 FROM unique_titles WHERE chat_id = ?1 AND user_id = ?2 LIMIT 1",
    )
    .bind(chat_id)
    .bind(user_id)
    .fetch_optional(pool)
    .await;

    matches!(result, Ok(Some(_)))
}
