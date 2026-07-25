use crate::db::{get_shop_item_by_id, get_shop_items, is_unique_taken, occupy_unique_title};
use crate::game::{combo_name, payout_for};
use crate::models::{Storage, UserData, DAILY_AMOUNT, SPIN_COST};
use chrono::Local;
use serde_json::Value;
use sqlx::sqlite::SqlitePool;

fn display_name(data: &UserData) -> String {
    let base = match &data.username {
        Some(u) => format!("@\u{200B}{u}"),
        None => data.first_name.clone(),
    };

    if let Some(ref title) = data.title {
        format!("{title} {base}")
    } else {
        base
    }
}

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
        .json(&serde_json::json!({ "chat_id": chat_id, "text": text, "parse_mode": "Markdown" }))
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
    let Some(from) = message.get("from") else {
        return;
    };
    let Some(user_id) = from["id"].as_i64() else {
        return;
    };
    let first_name = from["first_name"].as_str().unwrap_or("лудик без юзернейма");
    let username = from["username"].as_str().map(|s| s.to_string());
    let key = (chat_id, user_id);

    if let Some(mut entry) = storage.get_mut(&key) {
        let changed = entry.first_name != first_name || entry.username != username;
        entry.first_name = first_name.to_string();
        entry.username = username;
        if changed {
            entry.dirty = true;
        }
    }

    if let Some(text) = message.get("text").and_then(|t| t.as_str()) {
        if let Some(cmd_raw) = text.split_whitespace().next() {
            if cmd_raw.starts_with('/') {
                let cmd = cmd_raw.split('@').next().unwrap_or(cmd_raw);
                match cmd {
                    "/start" => {
                        send_message(
                            client,
                            base,
                            chat_id,
                            "Начинаем наше лудоприключение. Крутите слоты, чтобы проигрывать виртуальных манулов 🎰\n\
                             /daily — раз в день забрать 10 манулов.\n\
                             Кидай эмодзи 🎰 в чат — один прокрут стоит 1 манул.\n\
                             /balance — баланс, /top — рейтинг чата.\n\
                             /shop — магазин доступных для покупки званий (будут отображаться перед вашим именем в командах) \n\
                             *Если у Вас 0 на счету, то следующие крутки не будут учитываться!!*",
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
                            // Проверяем, есть ли у пользователя уникальное звание в этом чате
                            let has_unique =
                                crate::db::user_has_unique_title(pool, chat_id, user_id).await;
                            let reward = if has_unique {
                                DAILY_AMOUNT * 2
                            } else {
                                DAILY_AMOUNT
                            };

                            entry.manuly += reward;
                            entry.last_daily = Some(today);
                            entry.dirty = true;
                            let balance = entry.manuly;

                            let title_bonus_msg = if has_unique {
                                " (с учетом уникального звания x2)"
                            } else {
                                ""
                            };

                            send_message(
                            client,
                            base,
                            chat_id,
                            &format!("{first_name}, +{reward} манулов{title_bonus_msg}. Баланс: {balance} манулов"),
                        )
                        .await;
                        }
                    }
                    "/balance" => {
                        let display = storage
                            .get(&key)
                            .map(|d| display_name(&d))
                            .unwrap_or_else(|| first_name.to_string());
                        let manuly = storage.get(&key).map(|d| d.manuly).unwrap_or(0);

                        send_message(
                            client,
                            base,
                            chat_id,
                            &format!("***{display}***, твой баланс: `{manuly}` манулов"),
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
                    "/shop" => {
                        let items = get_shop_items(pool).await;
                        if items.is_empty() {
                            send_message(client, base, chat_id, "Магазин пока пуст.").await;
                            return;
                        }

                        let mut out = String::from("🛒 *Магазин званий и предметов:*\n\n");
                        let mut available_count = 0;

                        for item in items {
                            if item.is_unique && is_unique_taken(pool, chat_id, item.lot_id).await {
                                continue;
                            }

                            available_count += 1;
                            let uniqueness = if item.is_unique {
                                " (уникальное)"
                            } else {
                                ""
                            };
                            out.push_str(&format!(
                                "`#{}` — *{}*{} — `{}` манулов\n",
                                item.lot_id, item.name, uniqueness, item.price
                            ));
                        }

                        if available_count == 0 {
                            send_message(client, base, chat_id, "В данный момент все уникальные звания распроданы, а других товаров нет!").await;
                            return;
                        }

                        out.push_str("\nКупить можно командой: `/buy <id>`");
                        send_message(client, base, chat_id, &out).await;
                    }
                    "/buy" => {
                        let parts: Vec<&str> = text.split_whitespace().collect();
                        if parts.len() < 2 {
                            send_message(
                                client,
                                base,
                                chat_id,
                                "Укажите ID товара. Пример: `/buy 1`",
                            )
                            .await;
                            return;
                        }
                        let Ok(lot_id) = parts[1].parse::<i32>() else {
                            send_message(client, base, chat_id, "Неверный формат ID.").await;
                            return;
                        };

                        let Some(item) = get_shop_item_by_id(pool, lot_id).await else {
                            send_message(client, base, chat_id, "Товар с таким ID не найден.")
                                .await;
                            return;
                        };

                        if item.is_unique && is_unique_taken(pool, chat_id, lot_id).await {
                            send_message(
                                client,
                                base,
                                chat_id,
                                "Этот уникальный титул уже кем-то куплен в этом чате!",
                            )
                            .await;
                            return;
                        }

                        let mut entry = storage.entry(key).or_default();
                        if entry.manuly < item.price {
                            send_message(
                                client,
                                base,
                                chat_id,
                                &format!(
                                    "Недостаточно манулов! Нужно `{}`, а у вас `{}`.",
                                    item.price, entry.manuly
                                ),
                            )
                            .await;
                            return;
                        }

                        entry.manuly -= item.price;
                        entry.title = Some(item.name.clone());
                        entry.dirty = true;

                        if item.is_unique {
                            drop(entry);
                            occupy_unique_title(pool, chat_id, lot_id, user_id).await;
                        }

                        send_message(
                            client,
                            base,
                            chat_id,
                            &format!(
                                "Поздравляем с покупкой! Теперь ваше звание: *{}*",
                                item.name
                            ),
                        )
                        .await;
                    }
                    "/grant" => {
                        let is_admin = storage.get(&key).map(|d| d.is_admin).unwrap_or(false);
                        if !is_admin {
                            send_message(client, base, chat_id, "You have no power here.").await;
                            return;
                        }

                        let parts: Vec<&str> = text.split_whitespace().collect();
                        if parts.len() < 3 {
                            return;
                        }
                        let target = parts[1];
                        let Ok(amount) = parts[2].parse::<i64>() else {
                            return;
                        };

                        if target.eq_ignore_ascii_case("all") {
                            let mut count = 0;
                            for mut entry in storage.iter_mut() {
                                if entry.key().0 == chat_id {
                                    entry.manuly += amount;
                                    entry.dirty = true;
                                    count += 1;
                                }
                            }
                            send_message(
                                client,
                                base,
                                chat_id,
                                &format!("Насыпал {amount} манулов всем участникам этого чата (всего: {count})."),
                            )
                            .await;
                        } else {
                            let target_clean = target.trim_start_matches('@');
                            let mut found_key = None;
                            for entry in storage.iter() {
                                if entry.key().0 == chat_id {
                                    if let Some(ref uname) = entry.value().username {
                                        if uname.eq_ignore_ascii_case(target_clean) {
                                            found_key = Some(*entry.key());
                                            break;
                                        }
                                    }
                                }
                            }

                            if let Some(k) = found_key {
                                let mut entry = storage.get_mut(&k).unwrap();
                                entry.manuly += amount;
                                entry.dirty = true;
                                let new_balance = entry.manuly;
                                let name = display_name(&entry);
                                drop(entry);

                                send_message(
                                    client,
                                    base,
                                    chat_id,
                                    &format!(" Выдано {amount} манулов лудику {name}. Новый баланс: {new_balance}"),
                                )
                                .await;
                            }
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

    if entry.manuly < SPIN_COST {
        return;
    }

    entry.manuly -= SPIN_COST;
    let payout = (payout_for(value) as f64 * entry.coef) as i64;
    entry.manuly += payout;
    entry.dirty = true;
    let balance = entry.manuly;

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
