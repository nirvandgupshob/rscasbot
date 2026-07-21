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
}

impl Default for UserData {
    fn default() -> Self {
        Self {
            manuly: 0,
            last_daily: None,
            username: None,
            first_name: "лудик".to_string(),
        }
    }
}

impl UserData {
    pub fn can_claim_daily(&self, today: NaiveDate) -> bool {
        self.last_daily != Some(today)
    }
}

// Ключ — (chat_id, user_id): баланс и рейтинг считаются per-chat.
pub type Storage = Arc<DashMap<(i64, i64), UserData>>;
