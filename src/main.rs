use chrono::{Local, NaiveDate};
use dashmap::DashMap;
use serde_json::Value;
use sqlx::sqlite::{SqlitePool, SqlitePoolOptions};
use sqlx::Row;
use std::env;
use std::sync::Arc;
use std::time::Duration;

const DAILY_AMOUNT: i64 = 10;
const SPIN_COST: i64 = 1;

#[derive(Clone)]
struct UserData {
    manuly: i64,
    last_daily: Option<NaiveDate>,
    username: Option<String>,
    first_name: String,
}

impl Default for UserData {
    fn default() -> Self {
        Self {
            manuly: 0,
            last_daily: None,
            username: None,
            first_name: "игрок".to_string(),
        }
    }
}

// Как показывать игрока в топе/сообщениях: @username, если он есть у
// юзера в Telegram, иначе просто имя (без id — так топ читаемее).
fn display_name(data: &UserData) -> String {
    match &data.username {
        Some(u) => format!("@{u}"),
        None => data.first_name.clone(),
    }
}

// Ключ — (chat_id, user_id): баланс и рейтинг считаются per-chat.
type Storage = Arc<DashMap<(i64, i64), UserData>>;

// value от Telegram: 1..64. Совпадение всех трёх барабанов -> выигрыш.
fn payout_for(value: i64) -> i64 {
    match value {
        1 => 5,   // bar-bar-bar
        22 => 8,  // grape-grape-grape
        43 => 12, // lemon-lemon-lemon
        64 => 40, // 777 (джекпот)
        _ => 0,
    }
}

fn combo_name(value: i64) -> &'static str {
    match value {
        1 => "🍫🍫🍫",
        22 => "🍇🍇🍇",
        43 => "🍋🍋🍋",
        64 => "7️⃣7️⃣7️⃣  ДЖЕКПОТ",
        _ => "нет совпадений",
    }
}

// Апдейт форвардили -> игнорируем полностью, независимо от содержимого.
// Проверяем и актуальное поле forward_origin (Bot API 7.0+), и legacy-поля
// (forward_date/forward_from/forward_from_chat/forward_sender_name) на
// случай если сервер когда-либо отдаст старый формат.
fn is_forwarded(message: &Value) -> bool {
    const FORWARD_FIELDS: [&str; 5] = [
        "forward_origin",
        "forward_date",
        "forward_from",
        "forward_from_chat",
        "forward_sender_name",
    ];
    FORWARD_FIELDS.iter().any(|f| message.get(f).is_some())
}

async fn init_db() -> SqlitePool {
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
async fn load_storage(pool: &SqlitePool) -> Storage {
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
        };
        storage.insert((chat_id, user_id), data);
    }

    log::info!("Загружено {} записей из БД", storage.len());
    storage
}

// Пишет текущее состояние игрока в БД. Вызывается после каждого изменения
// баланса/last_daily/имени — при небольшой активности чата это не проблема
// для SQLite; если чатов/спамa станет много, легко заменить на batched-запись.
async fn persist(pool: &SqlitePool, chat_id: i64, user_id: i64, data: &UserData) {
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

async fn send_message(client: &reqwest::Client, base: &str, chat_id: i64, text: &str) {
    let url = format!("{base}/sendMessage");
    let resp = client
        .post(&url)
        .json(&serde_json::json!({ "chat_id": chat_id, "text": text }))
        .send()
        .await;
    if let Err(e) = resp {
        log::warn!("sendMessage failed: {e}");
    }
}

async fn handle_message(
    client: &reqwest::Client,
    base: &str,
    message: &Value,
    storage: &Storage,
    pool: &SqlitePool,
) {
    if is_forwarded(message) {
        return;
    }

    let Some(chat_id) = message["chat"]["id"].as_i64() else {
        return;
    };
    // Сообщения без "from" (например, анонимные админы/каналы) пропускаем —
    // нет однозначного игрока, которому можно засчитать баланс.
    let Some(from) = message.get("from") else {
        return;
    };
    let Some(user_id) = from["id"].as_i64() else {
        return;
    };
    let first_name = from["first_name"].as_str().unwrap_or("игрок");
    let username = from["username"].as_str().map(|s| s.to_string());
    let key = (chat_id, user_id);

    // Обновляем актуальные username/first_name на любое сообщение от
    // пользователя — они могут меняться, а нам нужны свежие для /top.
    // Пишем в БД только если что-то реально поменялось (иначе на каждое
    // сообщение в чате летел бы лишний UPDATE).
    let name_changed = {
        let mut entry = storage.entry(key).or_default();
        let changed = entry.first_name != first_name || entry.username != username;
        entry.first_name = first_name.to_string();
        entry.username = username;
        changed
    };
    if name_changed {
        let snapshot = storage.get(&key).unwrap().clone();
        persist(pool, chat_id, user_id, &snapshot).await;
    }

    // Команды
    if let Some(text) = message.get("text").and_then(|t| t.as_str()) {
        if let Some(cmd_raw) = text.split_whitespace().next() {
            if cmd_raw.starts_with('/') {
                // отрезаем возможный "@botname"
                let cmd = cmd_raw.split('@').next().unwrap_or(cmd_raw);
                match cmd {
                    "/start" => {
                        send_message(
                            client,
                            base,
                            chat_id,
                            "Начинаем наше лудоприключение 🎰\n\
                             /daily — раз в день забрать 10 манулов.\n\
                             Кидай эмодзи 🎰 в чат — один прокрут стоит 1 манула.\n\
                             /balance — баланс, /top — рейтинг чата.",
                        )
                        .await;
                    }
                    "/daily" => {
                        let today = Local::now().date_naive();
                        let mut entry = storage.entry(key).or_default();
                        if entry.last_daily == Some(today) {
                            send_message(
                                client,
                                base,
                                chat_id,
                                &format!("{first_name}, додепнуть бонуской можно только завтра."),
                            )
                            .await;
                        } else {
                            entry.manuly += DAILY_AMOUNT;
                            entry.last_daily = Some(today);
                            let balance = entry.manuly;
                            let snapshot = entry.clone();
                            drop(entry);
                            persist(pool, chat_id, user_id, &snapshot).await;
                            send_message(
                                client,
                                base,
                                chat_id,
                                &format!(
                                    "{first_name}, +{DAILY_AMOUNT} манулов. Баланс: {balance} манулов"
                                ),
                            )
                            .await;
                        }
                    }
                    "/balance" => {
                        let manuly = storage.get(&key).map(|d| d.manuly).unwrap_or(0);
                        send_message(
                            client,
                            base,
                            chat_id,
                            &format!("Твой баланс: {manuly} манулов"),
                        )
                        .await;
                    }
                    "/top" => {
                        let mut rows: Vec<(String, i64)> = storage
                            .iter()
                            .filter(|e| e.key().0 == chat_id)
                            .map(|e| (display_name(e.value()), e.value().manuly))
                            .collect();
                        rows.sort_by(|a, b| b.1.cmp(&a.1));

                        if rows.is_empty() {
                            send_message(client, base, chat_id, "Пока никто не играл.").await;
                        } else {
                            let mut out = String::from("🏆 Топ лудиков чата:\n");
                            for (i, (name, manuly)) in rows.iter().take(10).enumerate() {
                                out.push_str(&format!(
                                    "{}. {} — {} манулов\n",
                                    i + 1,
                                    name,
                                    manuly
                                ));
                            }
                            send_message(client, base, chat_id, &out).await;
                        }
                    }
                    _ => {}
                }
                return;
            }
        }
    }

    // Слот-машина
    let Some(dice) = message.get("dice") else {
        return;
    };
    if dice["emoji"].as_str() != Some("🎰") {
        return;
    }
    let Some(value) = dice["value"].as_i64() else {
        return;
    };

    let mut entry = storage.entry(key).or_default();

    // Не хватает манулов — молчим, чтобы не спамить в ответ на каждый
    // лишний брошенный смайлик без баланса.
    if entry.manuly < SPIN_COST {
        return;
    }

    entry.manuly -= SPIN_COST;
    let payout = payout_for(value);
    entry.manuly += payout;
    let balance = entry.manuly;
    let snapshot = entry.clone();
    drop(entry);
    persist(pool, chat_id, user_id, &snapshot).await;

    // На проигрыш тоже не отвечаем — иначе бот флудит на каждый спин.
    if payout > 0 {
        send_message(
            client,
            base,
            chat_id,
            &format!(
                "{first_name}: {} — выигрыш +{payout} манулов! Баланс: {balance}",
                combo_name(value)
            ),
        )
        .await;
    }
}

#[tokio::main]
async fn main() {
    pretty_env_logger::init();
    log::info!("Стартуем casino_bot...");

    let token = env::var("TELOXIDE_TOKEN").expect("TELOXIDE_TOKEN не задан в окружении");
    let base = format!("https://api.telegram.org/bot{token}");
    let client = reqwest::Client::new();

    let pool = init_db().await;
    let storage: Storage = load_storage(&pool).await;

    let mut offset: i64 = 0;

    loop {
        let url = format!("{base}/getUpdates?timeout=30&offset={offset}");
        let resp = match client.get(&url).send().await {
            Ok(r) => r,
            Err(e) => {
                log::warn!("getUpdates request failed: {e}");
                tokio::time::sleep(Duration::from_secs(2)).await;
                continue;
            }
        };

        let body: Value = match resp.json().await {
            Ok(v) => v,
            Err(e) => {
                log::warn!("failed to parse getUpdates response: {e}");
                tokio::time::sleep(Duration::from_secs(2)).await;
                continue;
            }
        };

        let Some(results) = body["result"].as_array() else {
            log::warn!("unexpected getUpdates response: {body}");
            tokio::time::sleep(Duration::from_secs(2)).await;
            continue;
        };

        for update in results {
            if let Some(update_id) = update["update_id"].as_i64() {
                offset = update_id + 1;
            }
            if let Some(message) = update.get("message") {
                handle_message(&client, &base, message, &storage, &pool).await;
            }
        }
    }
}
