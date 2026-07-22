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
        .expect("не удалось открыть/создать casino.db");

    sqlx::query(
        "CREATE TABLE IF NOT EXISTS users (
            chat_id     INTEGER NOT NULL,
            user_id     INTEGER NOT NULL,
            manuly      INTEGER NOT NULL DEFAULT 0,
            last_daily  TEXT,              -- 'YYYY-MM-DD' или NULL
            username    TEXT,
            first_name  TEXT NOT NULL DEFAULT '',
            updated_at  TEXT NOT NULL,      -- ISO-8601 таймстамп последнего изменения
            PRIMARY KEY (chat_id, user_id)
        )",
    )
    .execute(&pool)
    .await
    .expect("не удалось создать таблицу users");

    pool
}

// Поднимает весь кэш в память при старте, чтобы после рестарта бот не
// начинал играть "с нуля" — баланс и last_daily восстанавливаются из БД.
pub async fn load_storage(pool: &SqlitePool) -> Storage {
    let storage: Storage = Arc::new(DashMap::new());

    let rows =
        sqlx::query("SELECT chat_id, user_id, manuly, last_daily, username, first_name FROM users")
            .fetch_all(pool)
            .await
            .expect("не удалось прочитать users при старте");

    for row in rows {
        let chat_id: i64 = row.get("chat_id");
        let user_id: i64 = row.get("user_id");
        let last_daily: Option<String> = row.get("last_daily");
        let data = UserData {
            manuly: row.get("manuly"),
            last_daily: last_daily.and_then(|s| NaiveDate::parse_from_str(&s, "%Y-%m-%d").ok()),
            username: row.get("username"),
            first_name: row.get("first_name"),
            dirty: false,
        };
        storage.insert((chat_id, user_id), data);
    }
    log::info!("Загружено {} записей из БД", storage.len());
    storage
}

// Пишет текущее состояние игрока в БД. Вызывается после каждого изменения
// баланса/last_daily/имени — при небольшой активности чата это не проблема
// для SQLite; если чатов/спамa станет много, легко заменить на batched-запись.
pub async fn persist(pool: &SqlitePool, chat_id: i64, user_id: i64, data: &UserData) {
    let last_daily = data.last_daily.map(|d| d.format("%Y-%m-%d").to_string());
    let now = Local::now().to_rfc3339();

    let res = sqlx::query(
        "INSERT INTO users (chat_id, user_id, manuly, last_daily, username, first_name, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(chat_id, user_id) DO UPDATE SET
            manuly = excluded.manuly,
            last_daily = excluded.last_daily,
            username = excluded.username,
            first_name = excluded.first_name,
            updated_at = excluded.updated_at",
    )
    .bind(chat_id)
    .bind(user_id)
    .bind(data.manuly)
    .bind(last_daily)
    .bind(&data.username)
    .bind(&data.first_name)
    .bind(now)
    .execute(pool)
    .await;

    if let Err(e) = res {
        log::warn!("persist failed для ({chat_id}, {user_id}): {e}");
    }
}
