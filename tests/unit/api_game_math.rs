use super::*;
use crate::api::check_in::GameSession;

fn make_session(server: &mut mockito::Server) -> (GameSession, mockito::Mock) {
    let page = server
        .mock("GET", "/index.php")
        .with_header("set-cookie", "PHPSESSID=math; Path=/")
        .with_body(
            r#"<script>window.__INITIAL_STATE__ = {"csrfToken":"csrf","attest":{"seed":"s","difficulty":2,"attested":true,"signKey":"math-key"},"stats":{"game_tokens":100},"challenges":[]};</script>"#,
        )
        .expect(1)
        .create();
    let session = GameSession::new(&format!("{}/index.php", server.url())).unwrap();
    (session, page)
}

const SVG_17_MINUS_8: &str = concat!(
    r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 180 44">"#,
    r#"<g transform="translate(15.0,15.0)"><path d="M 3 3.5 L 5.5 1 L 5.5 13"/><path d="M 2.5 13 L 8.5 13"/></g>"#,
    r#"<g transform="translate(30.0,15.0)"><path d="M 1.8 1.5 L 8.5 1.5 L 3.8 13"/></g>"#,
    r#"<g transform="translate(50.0,15.0)"><path d="M 2 7 L 8 7"/></g>"#,
    r#"<g transform="translate(70.0,15.0)"><path d="M 5 6.8 C 2 6.2, 2 1.2, 5 1.2 C 8 1.2, 8 6.2, 5 6.8 C 1.5 7.4, 1.5 13, 5 13 C 8.5 13, 8.5 7.4, 5 6.8"/></g>"#,
    r#"<g transform="translate(90.0,15.0)"><path d="M 2 5.2 L 8 5.2"/><path d="M 2 8.8 L 8 8.8"/></g>"#,
    r#"<g transform="translate(110.0,15.0)"><path d="M 2.5 3.5 C 2.5 1, 7.8 1, 7.8 4 C 7.8 6.2, 5 6.8, 5 9.2"/><path d="M 5 12.2 L 5 12.8"/></g>"#,
    r#"</svg>"#
);

const SVG_25_PCT_OF_60: &str = concat!(
    r#"<svg xmlns="http://www.w3.org/2000/svg">"#,
    r#"<g transform="translate(90.0,10.0)"><path d="M 2 3 C 2 0.5, 8 0.5, 8 3 L 8 11 C 8 13.5, 2 13.5, 2 11 Z"/></g>"#,
    r#"<g transform="translate(10.0,10.0)"><path d="M 2 4 C 2 1, 8 1, 8 4 C 8 6.5, 2 9, 2 13 L 8.5 13"/></g>"#,
    r#"<g transform="translate(22.0,10.0)"><path d="M 8 1.5 L 2.5 1.5 L 2.2 6.5 C 4 5.2, 8.2 5.8, 8.2 9.5 C 8.2 12.8, 4 13.5, 1.8 11.8"/></g>"#,
    r#"<g transform="translate(36.0,10.0)"><path d="M 8 2 L 2 12"/><path d="M 2.8 2.5 C 1.5 2.5, 1.5 4.8, 2.8 4.8 C 4.1 4.8, 4.1 2.5, 2.8 2.5"/><path d="M 7.2 9.2 C 5.9 9.2, 5.9 11.5, 7.2 11.5 C 8.5 11.5, 8.5 9.2, 7.2 9.2"/></g>"#,
    r#"<g transform="translate(52.0,10.0)"><path d="M 5 5.5 C 2 5.5, 2 12.5, 5 12.5 C 8 12.5, 8 5.5, 5 5.5"/></g>"#,
    r#"<g transform="translate(64.0,10.0)"><path d="M 7.2 2 C 5 1.5, 4.2 2.8, 4.2 5 L 4.2 12.8"/><path d="M 2.2 6.2 L 6.8 6.2"/></g>"#,
    r#"<g transform="translate(78.0,10.0)"><path d="M 7.5 2 C 5 0.8, 2 2.5, 2 7.5 C 2 12.5, 8 13.5, 8 9.5 C 8 6.5, 2.5 6.2, 2 8.5"/></g>"#,
    r#"</svg>"#
);

const SVG_42_DIV_6: &str = concat!(
    r#"<svg xmlns="http://www.w3.org/2000/svg">"#,
    r#"<g transform="translate(17.7,13)"><path d="M 7 13 L 7 1 L 1.5 9.2 L 9 9.2"/></g>"#,
    r#"<g transform="translate(33.7,13)"><path d="M 2 4 C 2 1, 8 1, 8 4 C 8 6.5, 2 9, 2 13 L 8.5 13"/></g>"#,
    r#"<g transform="translate(57.5,13)"><path d="M 1.5 7 L 8.5 7"/><path d="M 5 3.2 L 5 3.6"/><path d="M 5 10.4 L 5 10.8"/></g>"#,
    r#"<g transform="translate(79.8,13)"><path d="M 7.5 2 C 5 0.8, 2 2.5, 2 7.5 C 2 12.5, 8 13.5, 8 9.5 C 8 6.5, 2.5 6.2, 2 8.5"/></g>"#,
    r#"<g transform="translate(105.7,13)"><path d="M 2 5.2 L 8 5.2"/><path d="M 2 8.8 L 8 8.8"/></g>"#,
    r#"<g transform="translate(129.5,13)"><path d="M 2.5 3.5 C 2.5 1, 7.8 1, 7.8 4 C 7.8 6.2, 5 6.8, 5 9.2"/><path d="M 5 12.2 L 5 12.8"/></g>"#,
    r#"</svg>"#
);

const SVG_AVG_28_16_19: &str = concat!(
    r#"<svg xmlns="http://www.w3.org/2000/svg">"#,
    r#"<g transform="translate(18.1,13)"><path d="M 7.5 5.5 L 7.5 12.5"/><path d="M 7.5 7 C 6 5, 2 5.5, 2 9 C 2 12.5, 6 13, 7.5 11"/></g>"#,
    r#"<g transform="translate(32.8,13)"><path d="M 2 5.5 L 5 12.5 L 8 5.5"/></g>"#,
    r#"<g transform="translate(49.2,13)"><path d="M 7.5 7 C 6 5, 2 5.5, 2 9 C 2 12, 6 12.5, 7.5 10.8 L 7.5 13.2 C 7.5 15.2, 3.5 15.5, 2.5 14.2"/></g>"#,
    r#"<g transform="translate(63.0,13)"><path d="M 6.8 1 C 2.8 4.5, 2.8 9.5, 6.8 13"/></g>"#,
    r#"<g transform="translate(77.5,13)"><path d="M 2 4 C 2 1, 8 1, 8 4 C 8 6.5, 2 9, 2 13 L 8.5 13"/></g>"#,
    r#"<g transform="translate(93.7,13)"><path d="M 5 6.8 C 2 6.2, 2 1.2, 5 1.2 C 8 1.2, 8 6.2, 5 6.8 C 1.5 7.4, 1.5 13, 5 13 C 8.5 13, 8.5 7.4, 5 6.8"/></g>"#,
    r#"<g transform="translate(107.5,13)"><path d="M 5.2 11.5 L 4 14"/></g>"#,
    r#"<g transform="translate(132.5,13)"><path d="M 3 3.5 L 5.5 1 L 5.5 13"/><path d="M 2.5 13 L 8.5 13"/></g>"#,
    r#"<g transform="translate(146.3,13)"><path d="M 7.5 2 C 5 0.8, 2 2.5, 2 7.5 C 2 12.5, 8 13.5, 8 9.5 C 8 6.5, 2.5 6.2, 2 8.5"/></g>"#,
    r#"<g transform="translate(161.8,13)"><path d="M 5.2 11.5 L 4 14"/></g>"#,
    r#"<g transform="translate(185.5,13)"><path d="M 3 3.5 L 5.5 1 L 5.5 13"/><path d="M 2.5 13 L 8.5 13"/></g>"#,
    r#"<g transform="translate(201.4,13)"><path d="M 8 6 C 7.5 8, 2 7.8, 2 4.5 C 2 1, 8 1, 8 6.5 C 8 11.5, 5 13.2, 2.5 12"/></g>"#,
    r#"<g transform="translate(216.7,13)"><path d="M 3.2 1 C 7.2 4.5, 7.2 9.5, 3.2 13"/></g>"#,
    r#"<g transform="translate(240.2,13)"><path d="M 2 5.2 L 8 5.2"/><path d="M 2 8.8 L 8 8.8"/></g>"#,
    r#"<g transform="translate(263.1,13)"><path d="M 2.5 3.5 C 2.5 1, 7.8 1, 7.8 4 C 7.8 6.2, 5 6.8, 5 9.2"/><path d="M 5 12.2 L 5 12.8"/></g>"#,
    r#"</svg>"#
);

#[test]
fn decodes_svg_questions_even_when_groups_are_out_of_order() {
    assert_eq!(decode_question_svg(SVG_17_MINUS_8).unwrap(), "17-8=?");
    assert_eq!(decode_question_svg(SVG_25_PCT_OF_60).unwrap(), "25%of60");
    assert_eq!(decode_question_svg(SVG_42_DIV_6).unwrap(), "42÷6=?");
    assert_eq!(
        decode_question_svg(SVG_AVG_28_16_19).unwrap(),
        "avg(28,16,19)=?"
    );
    assert_eq!(
        solve(&json!({"question_svg": SVG_17_MINUS_8, "options": [11, 9, 10, 12]})).unwrap(),
        "9"
    );
    assert_eq!(
        solve(&json!({"question_svg": SVG_25_PCT_OF_60, "options": [12, 15, 20, 25]})).unwrap(),
        "15"
    );
    assert_eq!(
        solve(&json!({"question_svg": SVG_42_DIV_6, "options": [3, 5, 9, 7]})).unwrap(),
        "7"
    );
    assert_eq!(
        solve(&json!({"question_svg": SVG_AVG_28_16_19, "options": [33, 21, 19, 17]})).unwrap(),
        "21"
    );
}

#[test]
fn complete_spa_game_uses_inline_next_question_without_get_question() {
    let mut server = mockito::Server::new();
    let (session, page) = make_session(&mut server);
    let stage = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let observed = stage.clone();
    let request = server
        .mock("POST", "/api/math_play.php")
        .match_header("cookie", "PHPSESSID=math")
        .match_header("x-csrf-token", "csrf")
        .match_header(
            "x-req-sig",
            mockito::Matcher::Regex(r"^[0-9a-f]{64}$".into()),
        )
        .with_body_from_request(move |request| {
            let body = String::from_utf8_lossy(request.body().unwrap());
            let step = observed.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let value = if step == 0 {
                assert!(body.contains("start_game"));
                json!({
                    "success": true,
                    "question": {
                        "level": 1,
                        "question_svg": SVG_17_MINUS_8,
                        "options": [11, 9, 10, 12],
                        "time": 25
                    }
                })
            } else if step < 10 {
                assert!(body.contains("submit_answer"));
                assert!(body.contains("\r\n9\r\n"));
                json!({
                    "success": true,
                    "result": "correct",
                    "score": step * 5,
                    "next_question": {
                        "level": step + 1,
                        "question_svg": SVG_17_MINUS_8,
                        "options": [11, 9, 10, 12],
                        "time": 25
                    }
                })
            } else {
                assert!(body.contains("submit_answer"));
                assert!(body.contains("\r\n9\r\n"));
                json!({
                    "success": true,
                    "result": "win",
                    "total_score": 100,
                    "stats": { "game_tokens": 75, "weekly_points": 3800 }
                })
            };
            value.to_string().into_bytes()
        })
        .expect(11)
        .create();

    let mut answers = 0;
    let mut waited_levels = Vec::new();
    let response = play(
        &session,
        &format!("{}/api/math_play.php", server.url()),
        |item| {
            answers += 1;
            assert_eq!(item["level"], answers);
            assert_eq!(item["question"], "17-8=?");
            assert_eq!(item["answer"], "9");
        },
        |_| panic!("Must not prompt"),
        |level, delay| {
            assert!(delay > Duration::from_secs(2));
            waited_levels.push(level);
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(answers, 10);
    assert_eq!(waited_levels, (1..=10).collect::<Vec<_>>());
    assert_eq!(response["result"], "win");
    assert_eq!(response["total_score"], 100);
    page.assert();
    request.assert();
}

#[test]
fn failed_start_is_not_retried() {
    let mut server = mockito::Server::new();
    let (session, page) = make_session(&mut server);
    let start = server
        .mock("POST", "/api/math_play.php")
        .match_body(mockito::Matcher::Regex("(?s)start_game".into()))
        .with_body(r#"{"success":false,"error":"Insufficient tokens"}"#)
        .expect(1)
        .create();
    assert!(
        play(
            &session,
            &format!("{}/api/math_play.php", server.url()),
            |_| panic!("Must not answer"),
            |_| panic!("Must not prompt"),
            |_, _| panic!("Must not wait")
        )
        .is_err()
    );
    page.assert();
    start.assert();
}

#[test]
fn solves_captured_question_types_without_guessing() {
    for (question, answer) in [
        ("6 + 6", 12),
        ("6 - 4", 2),
        ("11 + 3 × 9", 38),
        ("120 ÷ 10", 12),
        ("(5 × 10) + (4 × 3)", 62),
        ("25% of 8", 2),
        ("25%of60=?", 15),
        ("avg(22, 26, 12)", 20),
    ] {
        assert_eq!(
            solve(&json!({"question": question, "options": [answer, 999]})).unwrap(),
            answer.to_string()
        );
    }
    for question in ["1 / 0", "unknown(5)", "1 + 1"] {
        assert!(solve(&json!({"question": question, "options": [999]})).is_err());
    }
}

#[test]
fn unknown_svg_glyph_falls_back_to_manual_answer() {
    let mut server = mockito::Server::new();
    let (session, page) = make_session(&mut server);
    let start = server
        .mock("POST", "/api/math_play.php")
        .match_body(mockito::Matcher::Regex(
            r#"(?s)name="action".*start_game"#.into(),
        ))
        .with_body(
            json!({
                "success": true,
                "question": {
                    "level": 1,
                    "question_svg": r#"<svg><g transform="translate(10,10)"><path d="M 0 0 L 99 99"/></g></svg>"#,
                    "options": [2, 4]
                }
            })
            .to_string(),
        )
        .expect(1)
        .create();
    let answer = server
        .mock("POST", "/api/math_play.php")
        .match_body(mockito::Matcher::Regex(
            r#"(?s)name="action".*submit_answer.*name="answer"\r\n\r\n2\r\n"#.into(),
        ))
        .with_body(r#"{"success":true,"result":"win","total_score":155}"#)
        .expect(1)
        .create();
    let response = play(
        &session,
        &format!("{}/api/math_play.php", server.url()),
        |_| (),
        |_| Ok("2".into()),
        |_, _| Ok(()),
    )
    .unwrap();
    assert_eq!(response["result"], "win");
    page.assert();
    start.assert();
    answer.assert();
}
