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
