use crate::models::{Storage, UserData};
use chrono::{Local, NaiveDate};
use dashmap::DashMap;
use sqlx::sqlite::{SqlitePool, SqlitePoolOptions};
use sqlx::Row;
use std::sync::Arc;

pub async fn init_db() -> SqlitePool {
    // mode=rwc: создаёт файл, если его ещё нет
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
            coef  REAL NOT NULL DEFAULT 1.0,
            updated_at  TEXT NOT NULL,
            PRIMARY KEY (chat_id, user_id)
        )",
    )
    .execute(&pool)
    .await
    .expect("unable to create table users");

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
