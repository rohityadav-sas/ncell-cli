use super::*;

#[test]
fn parses_leaderboard_json_and_optional_performance() {
    let payload = json!({
        "success": true,
        "week_info": {
            "week_number": "49",
            "range_label": "Dec 06 – Dec 12"
        },
        "last_week_info": {
            "range_label": "Nov 29 – Dec 05",
            "performance": { "rank": 5474, "points": 5520, "prize": null }
        },
        "my_performance": {
            "rank": 975,
            "weekly_points": 3640,
            "game_tokens": 105,
            "days_active": 3
        },
        "prize_tiers": [
            { "rank": "1 – 10", "amount": "50GB" }
        ],
        "top_users": [
            {
                "masked_number": "9805•••791",
                "weekly_points": 13192,
                "check_ins": 3,
                "rank": 1
            }
        ]
    });
    let response = parse_leaderboard(&payload).unwrap();
    assert_eq!(response["week"], "Week 49 • Dec 06 – Dec 12");
    assert_eq!(response["performance"]["rank"], 975);
    assert_eq!(response["performance"]["points"], 3640);
    assert_eq!(response["performance"]["tokens"], 105);
    assert_eq!(response["performance"]["streak_days"], 3);
    assert_eq!(response["last_week"]["rank"], 5474);
    assert_eq!(response["prizes"][0]["ranks"], "1 – 10");
    assert_eq!(response["prizes"][0]["reward"], "50GB");
    assert_eq!(response["players"][0]["number"], "9805•••791");
    assert_eq!(response["players"][0]["points"], 13192);
    assert_eq!(response["players"][0]["activity"], "3 days active");

    assert!(parse_leaderboard(&json!({"success": false})).is_err());
}
