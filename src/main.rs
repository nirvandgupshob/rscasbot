mod db;
mod game;
mod handlers;
mod models;

use crate::db::{init_db, load_storage};
use crate::handlers::handle_message;
use crate::models::Storage;
use serde_json::Value;
use std::env;
use std::time::Duration;
use tokio::{signal, time};

#[tokio::main]
async fn main() {
    pretty_env_logger::init();
    log::info!("Starting the bot...");

    let token = env::var("TELOXIDE_TOKEN").expect("TELOXIDE_TOKEN не задан в окружении");
    let base = format!("https://api.telegram.org/bot{token}");
    let client = reqwest::Client::new();

    let pool = init_db().await;
    let storage: Storage = load_storage(&pool).await;

    let mut offset: i64 = 0;

    // Запускаем фоновый сохранятор (flusher)
    let storage_clone = storage.clone();
    let pool_clone = pool.clone();

    tokio::spawn(async move {
        let mut interval = time::interval(Duration::from_secs(10));
        loop {
            interval.tick().await;

            let mut dirty_items = Vec::new();
            for mut entry in storage_clone.iter_mut() {
                if entry.dirty {
                    entry.dirty = false;
                    let (chat_id, user_id) = *entry.key();
                    let data = entry.value().clone();
                    dirty_items.push((chat_id, user_id, data));
                }
            }

            for (chat_id, user_id, data) in dirty_items {
                crate::db::persist(&pool_clone, chat_id, user_id, &data).await;
            }
        }
    });
    tokio::select! {
        _ = async {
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
                        handle_message(&client, &base, message, &storage).await;
                    }
                }
            }
        } => {}

        _ = signal::ctrl_c() => {
            log::info!("Shutin' down, saving data to DB");

            for mut entry in storage.iter_mut() {
                if entry.dirty {
                    entry.dirty = false;
                    let (chat_id, user_id) = *entry.key();
                    let data = entry.value().clone();
                    crate::db::persist(&pool, chat_id, user_id, &data).await;
                }
            }

            log::info!("all squared, cap");
        }
    }
}
