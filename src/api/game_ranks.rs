use crate::error::{Error, Result};
use serde_json::{Value, json};

pub(super) fn fetch(session: &super::check_in::GameSession) -> Result<Value> {
    fetch_at(session, &super::game_endpoint("api/leaderboard.php"))
}

fn fetch_at(session: &super::check_in::GameSession, endpoint: &str) -> Result<Value> {
    let (status, data) = session.api_get(endpoint, "Game website")?;
    if !(200..300).contains(&status) || data["success"] != true {
        return Err(Error::CheckIn {
            message: super::check_in::clean_message(
                data["message"]
                    .as_str()
                    .or_else(|| data["error"].as_str())
                    .unwrap_or("Failed to load leaderboard"),
            ),
            status,
            response: Box::new(data),
        });
    }
    parse_leaderboard(&data)
}

fn parse_leaderboard(data: &Value) -> Result<Value> {
    if data["success"] != true {
        return Err(Error::InvalidResponse);
    }

    let week_info = &data["week_info"];
    let range_label = week_info["range_label"].as_str().unwrap_or("");
    let week_num = week_info["week_number"]
        .as_str()
        .map(str::to_owned)
        .or_else(|| week_info["week_number"].as_u64().map(|n| n.to_string()))
        .unwrap_or_default();
    let week = match (week_num.is_empty(), range_label.is_empty()) {
        (false, false) => format!("Week {week_num} • {range_label}"),
        (false, true) => format!("Week {week_num}"),
        (true, false) => range_label.to_owned(),
        (true, true) => String::new(),
    };

    let performance = data
        .get("my_performance")
        .filter(|value| value.is_object())
        .map(|my| {
            json!({
                "rank": my["rank"],
                "points": my["weekly_points"],
                "tokens": my["game_tokens"],
                "streak_days": my["days_active"],
                "period": range_label,
            })
        });

    let last_week = data["last_week_info"]
        .get("performance")
        .filter(|value| value.is_object())
        .map(|lw| {
            let prize = match &lw["prize"] {
                Value::String(s) => s.as_str(),
                Value::Object(map) => map.get("amount").and_then(Value::as_str).unwrap_or("-"),
                _ => "-",
            };
            json!({
                "rank": lw["rank"],
                "points": lw["points"],
                "prize": prize,
                "period": data["last_week_info"]["range_label"].as_str().unwrap_or(""),
            })
        });

    let prizes: Vec<Value> = data["prize_tiers"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|tier| {
            json!({
                "ranks": tier["rank"],
                "reward": tier["amount"],
            })
        })
        .collect();

    let players: Vec<Value> = data["top_users"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|user| {
            let activity = match user["check_ins"].as_u64() {
                Some(1) => "1 day active".to_owned(),
                Some(n) => format!("{n} days active"),
                None => String::new(),
            };
            let points = if !user["weekly_points"].is_null() {
                &user["weekly_points"]
            } else {
                &user["checkin_points"]
            };
            json!({
                "rank": user["rank"],
                "number": user["masked_number"],
                "activity": activity,
                "points": points,
            })
        })
        .collect();

    Ok(json!({
        "week": week,
        "performance": performance,
        "last_week": last_week,
        "prizes": prizes,
        "players": players,
    }))
}

#[cfg(test)]
#[path = "../../tests/unit/api_game_ranks.rs"]
mod tests;
