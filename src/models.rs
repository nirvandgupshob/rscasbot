use chrono::NaiveDate;
use dashmap::DashMap;
use std::sync::Arc;

// Amount of manuls you recive once a day
pub const DAILY_AMOUNT: i64 = 10;
// Spin cost in manuls
pub const SPIN_COST: i64 = 1;
// Seconds between flushes of data to a DataBase
pub const FLUSH_INTERVAL: u64 = 30;

#[derive(Clone)]
pub struct UserData {
    pub manuly: i64,
    pub last_daily: Option<NaiveDate>,
    pub username: Option<String>,
    pub first_name: String,
    pub title: Option<String>,
    pub is_admin: bool,
    pub coef: f64,
    pub dirty: bool,
}

impl Default for UserData {
    fn default() -> Self {
        Self {
            manuly: 0,
            last_daily: None,
            username: None,
            first_name: "лудик".to_string(),
            title: None,
            is_admin: false,
            coef: 1.0,
            dirty: false,
        }
    }
}
#[derive(Clone)]
pub struct ShopItem {
    pub lot_id: i32,
    pub name: String,
    pub price: i64,
    pub is_unique: bool,
}

// Ключ — (chat_id, user_id): баланс и рейтинг считаются per-chat.
pub type Storage = Arc<DashMap<(i64, i64), UserData>>;
