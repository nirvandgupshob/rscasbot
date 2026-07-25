pub fn payout_for(value: i64) -> i64 {
    match value {
        1 => 5,   // bar-bar-bar
        22 => 8,  // grape-grape-grape
        43 => 12, // lemon-lemon-lemon
        64 => 35, // 777 (джекпот)
        _ => 0,
    }
}

pub fn combo_name(value: i64) -> &'static str {
    match value {
        1 => "🍫🍫🍫",
        22 => "🍇🍇🍇",
        43 => "🍋🍋🍋",
        64 => "7️⃣7️⃣7️⃣  ДЖЕКПОТ",
        _ => "нет совпадений",
    }
}
