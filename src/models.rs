use chrono::NaiveDate;
use dashmap::DashMap;
use std::sync::Arc;

pub const DAILY_AMOUNT: i64 = 10;
pub const SPIN_COST: i64 = 1;

#[derive(Clone)]
pub struct UserData {
    pub manuly: i64,
    pub last_daily: Option<NaiveDate>,
    pub username: Option<String>,
    pub first_name: String,
    pub dirty: bool,
}

impl Default for UserData {
    fn default() -> Self {
        Self {
            manuly: 0,
            last_daily: None,
            username: None,
            first_name: "лудик".to_string(),
            dirty: false,
        }
    }
}

// Ключ — (chat_id, user_id): баланс и рейтинг считаются per-chat.
pub type Storage = Arc<DashMap<(i64, i64), UserData>>;
