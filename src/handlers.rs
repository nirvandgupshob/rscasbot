use crate::db::persist;
use crate::game::{combo_name, payout_for};
use crate::models::{Storage, UserData, DAILY_AMOUNT, SPIN_COST};
use chrono::Local;
use serde_json::Value;
use sqlx::SqlitePool; // или use sqlx::sqlite::SqlitePool;

// Как показывать игрока в топе/сообщениях: @username, если он есть у
// юзера в Telegram, иначе просто имя (без id — так топ читаемее).
//
// Между "@" и ником — zero-width space (невидимый символ). Он ломает
// Telegram-парсер упоминаний, так что "@username" в /top выглядит как
// обычный текст и НЕ триггерит уведомление/пуш у пользователя.
fn display_name(data: &UserData) -> String {
    match &data.username {
        Some(u) => format!("@\u{200B}{u}"),
        None => data.first_name.clone(),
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
pub async fn handle_message(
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
    let first_name = from["first_name"].as_str().unwrap_or("лудик");
    let username = from["username"].as_str().map(|s| s.to_string());
    let key = (chat_id, user_id);

    // Обновляем актуальные username/first_name — но ТОЛЬКО у тех, кто уже
    // есть в storage (то есть реально играл: брал /daily или крутил 🎰).
    // storage.entry(...).or_default() тут нельзя — это создавало бы запись
    // для любого, кто просто написал что-то в чат, и такие "пустышки" потом
    // всплывали в /top.
    let name_changed = if let Some(mut entry) = storage.get_mut(&key) {
        let changed = entry.first_name != first_name || entry.username != username;
        entry.first_name = first_name.to_string();
        entry.username = username;
        changed
    } else {
        false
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
                            "Начинаем наше лудоприключение. Крутите казик, чтобы проигрывать виртуальных манулов 🎰\n\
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
                                &format!("{first_name}, получить бонуску для додепа сможешь только завтра "),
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
                                &format!("{first_name}, +{DAILY_AMOUNT} манулов. Баланс: {balance} манулов"),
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
