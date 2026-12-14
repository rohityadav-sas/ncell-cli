use super::*;

fn boot_html(csrf: &str, tokens: u64, sign_key: Option<&str>, challenges_json: &str) -> String {
    let attest = match sign_key {
        Some(key) => {
            format!(r#"{{"seed":"seed123","difficulty":2,"attested":true,"signKey":"{key}"}}"#)
        }
        None => r#"{"seed":"seed123","difficulty":2,"attested":false,"signKey":""}"#.to_owned(),
    };
    format!(
        r#"<!doctype html><html><body><span id="hud-token-val">{tokens}</span><script>
window.__INITIAL_STATE__ = {{"csrfToken":"{csrf}","attest":{attest},"stats":{{"game_tokens":{tokens},"weekly_points":100}},"challenges":{challenges_json}}};
</script></body></html>"#
    )
}

#[test]
fn scratch_reuses_cookie_signs_requests_and_does_not_retry_errors() {
    let mut server = mockito::Server::new();
    let page = server
        .mock("GET", "/index.php")
        .match_header("user-agent", WEB_UA)
        .with_header("set-cookie", "PHPSESSID=scratch; Path=/")
        .with_body(boot_html("csrf", 100, Some("test-sign-key"), "[]"))
        .expect(1)
        .create();
    let game = GameSession::new(&format!("{}/index.php", server.url())).unwrap();
    assert_eq!(game.tokens, Some(100));
    for (body, valid) in [
        (
            r#"{"success":true,"reward":"50","value":50,"cost":25,"stats":{"game_tokens":75,"weekly_points":150}}"#,
            true,
        ),
        (r#"{"success":false,"error":"Insufficient tokens"}"#, false),
        (r#"{"success":true}"#, false),
    ] {
        let reward = server
            .mock("POST", "/api/scratch_play.php")
            .match_header("cookie", "PHPSESSID=scratch")
            .match_header("user-agent", WEB_UA)
            .match_header("x-requested-with", "XMLHttpRequest")
            .match_header("x-csrf-token", "csrf")
            .match_header("x-req-ts", mockito::Matcher::Regex(r"^\d+$".into()))
            .match_header(
                "x-req-nonce",
                mockito::Matcher::Regex(r"^[0-9a-f]{24}$".into()),
            )
            .match_header(
                "x-req-sig",
                mockito::Matcher::Regex(r"^[0-9a-f]{64}$".into()),
            )
            .match_body(mockito::Matcher::Regex(
                r#"(?s)name="csrf_token"\r\n\r\ncsrf\r\n"#.into(),
            ))
            .with_body(body)
            .expect(1)
            .create();
        assert_eq!(
            game.scratch_at(&format!("{}/api/scratch_play.php", server.url()))
                .is_ok(),
            valid
        );
        reward.assert();
        reward.remove();
    }
    page.assert();
}

#[test]
fn attests_on_first_signed_post_and_reattests_on_rotation() {
    let mut server = mockito::Server::new();
    let page = server
        .mock("GET", "/index.php")
        .with_header("set-cookie", "PHPSESSID=att; Path=/")
        .with_body(boot_html("csrf-att", 80, None, "[]"))
        .expect(1)
        .create();
    let attest1 = server
        .mock("POST", "/api/attest.php")
        .match_header("cookie", "PHPSESSID=att")
        .match_header("x-requested-with", "XMLHttpRequest")
        .match_body(mockito::Matcher::AllOf(vec![
            mockito::Matcher::Regex(r#"(?s)name="csrf_token"\r\n\r\ncsrf-att\r\n"#.into()),
            mockito::Matcher::Regex(r#"(?s)name="proof"\r\n\r\n00[0-9a-f]{62}\r\n"#.into()),
        ]))
        .with_body(r#"{"success":true,"sign_key":"key-1"}"#)
        .expect(1)
        .create();
    let spin_rotate = server
        .mock("POST", "/api/spin_play.php")
        .with_body(
            r#"{"success":false,"code":"ATTESTATION_REQUIRED","challenge":{"seed":"seed-new","difficulty":2}}"#,
        )
        .expect(1)
        .create();
    let attest2 = server
        .mock("POST", "/api/attest.php")
        .with_body(r#"{"success":true,"sign_key":"key-2"}"#)
        .expect(1)
        .create();
    let spin_ok = server
        .mock("POST", "/api/spin_play.php")
        .with_body(r#"{"success":true,"value":50,"stats":{"game_tokens":55,"weekly_points":200}}"#)
        .expect(1)
        .create();

    let game = GameSession::new(&format!("{}/index.php", server.url())).unwrap();
    let result = game
        .spin_at(&format!("{}/api/spin_play.php", server.url()))
        .unwrap();
    assert_eq!(result["value"], 50);
    assert_eq!(game.sign_key.borrow().as_str(), "key-2");
    for m in [page, attest1, spin_rotate, attest2, spin_ok] {
        m.assert();
    }
}

#[test]
fn readonly_session_does_not_require_csrf_and_never_submits_rewards_without_it() {
    let mut server = mockito::Server::new();
    let page = server
        .mock("GET", "/index")
        .with_body("<span id='hud-token-val'>50</span>")
        .expect(1)
        .create();
    let query = server
        .mock("GET", "/status")
        .match_header("x-requested-with", "XMLHttpRequest")
        .with_body(r#"{"success":true,"challenges":[]}"#)
        .expect(1)
        .create();
    let mut game = GameSession::open(&format!("{}/index", server.url())).unwrap();
    assert_eq!(game.tokens, Some(50));
    assert_eq!(
        game.tasks_at(&format!("{}/status", server.url())).unwrap()["success"],
        true
    );
    assert!(game.spin().is_err());
    assert!(game.scratch().is_err());
    assert!(
        game.claim(&[1], |_| panic!("Must not submit"), |_, _| Ok(()))
            .is_err()
    );
    assert!(
        game.math(
            |_| panic!("Must not submit"),
            |_| panic!("Must not prompt"),
            |_, _| Ok(())
        )
        .is_err()
    );
    page.assert();
    query.assert();
}

#[test]
fn link_task_runs_start_link_then_claim_and_non_link_claims_directly() {
    let mut server = mockito::Server::new();
    let challenges = r#"[{"id":1,"category":"link","min_wait_seconds":15,"rewarded":0},{"id":22,"category":"game","rewarded":0}]"#;
    let page = server
        .mock("GET", "/index.php")
        .with_header("set-cookie", "PHPSESSID=tasks; Path=/")
        .with_body(boot_html("shared-csrf", 50, Some("sign-k"), challenges))
        .expect(1)
        .create();
    let start_link = server
        .mock("POST", "/api/record_activity.php")
        .match_header("cookie", "PHPSESSID=tasks")
        .match_body(mockito::Matcher::AllOf(vec![
            mockito::Matcher::Regex(r#"(?s)name="action"\r\n\r\nstart_link\r\n"#.into()),
            mockito::Matcher::Regex(r#"(?s)name="activity_id"\r\n\r\n1\r\n"#.into()),
        ]))
        .with_body(r#"{"success":true,"activity_id":1,"min_wait_seconds":15}"#)
        .expect(1)
        .create();
    let claim_link = server
        .mock("POST", "/api/record_activity.php")
        .match_header("cookie", "PHPSESSID=tasks")
        .match_body(mockito::Matcher::AllOf(vec![
            mockito::Matcher::Regex(r#"(?s)name="action"\r\n\r\nclaim\r\n"#.into()),
            mockito::Matcher::Regex(r#"(?s)name="activity_id"\r\n\r\n1\r\n"#.into()),
        ]))
        .with_body(
            r#"{"success":true,"points_awarded":25,"new_token_balance":75,"new_week_points":100}"#,
        )
        .expect(1)
        .create();
    let claim_game = server
        .mock("POST", "/api/record_activity.php")
        .match_header("cookie", "PHPSESSID=tasks")
        .match_body(mockito::Matcher::AllOf(vec![
            mockito::Matcher::Regex(r#"(?s)name="action"\r\n\r\nclaim\r\n"#.into()),
            mockito::Matcher::Regex(r#"(?s)name="activity_id"\r\n\r\n22\r\n"#.into()),
        ]))
        .with_body(
            r#"{"success":true,"points_awarded":50,"new_token_balance":100,"new_week_points":150}"#,
        )
        .expect(1)
        .create();

    let mut game = GameSession::new(&format!("{}/index.php", server.url())).unwrap();
    let events = std::cell::RefCell::new(Vec::new());
    game.claim_at(
        &[1, 22],
        &format!("{}/api", server.url()),
        &mut |item| {
            events
                .borrow_mut()
                .push(format!("task:{}", item["id"].as_u64().unwrap()));
        },
        &mut |id, delay| {
            events
                .borrow_mut()
                .push(format!("wait:{id}:{}s", delay.as_secs()));
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(*events.borrow(), vec!["wait:1:15s", "task:1", "task:22"]);
    assert_eq!(game.tokens, Some(100));
    for m in [page, start_link, claim_link, claim_game] {
        m.assert();
    }
}

#[test]
fn link_tasks_wait_sequentially_default_to_15s_and_skip_wait_when_not_needed() {
    let mut server = mockito::Server::new();
    let challenges = r#"[
        {"id":1,"category":"link","rewarded":0},
        {"id":2,"category":"link","min_wait_seconds":15,"rewarded":0},
        {"id":3,"category":"link","min_wait_seconds":15,"rewarded":1},
        {"id":4,"category":"link","min_wait_seconds":15,"rewarded":0}
    ]"#;
    let page = server
        .mock("GET", "/index.php")
        .with_body(boot_html("csrf", 50, Some("key"), challenges))
        .expect(1)
        .create();
    let mut mocks = vec![page];
    for id in [1u64, 2] {
        mocks.push(
            server
                .mock("POST", "/api/record_activity.php")
                .match_body(mockito::Matcher::AllOf(vec![
                    mockito::Matcher::Regex(r#"(?s)name="action"\r\n\r\nstart_link\r\n"#.into()),
                    mockito::Matcher::Regex(format!(r#"(?s)name="activity_id"\r\n\r\n{id}\r\n"#)),
                ]))
                .with_body(format!(r#"{{"success":true,"activity_id":{id}}}"#))
                .expect(1)
                .create(),
        );
        mocks.push(
            server
                .mock("POST", "/api/record_activity.php")
                .match_body(mockito::Matcher::AllOf(vec![
                    mockito::Matcher::Regex(r#"(?s)name="action"\r\n\r\nclaim\r\n"#.into()),
                    mockito::Matcher::Regex(format!(r#"(?s)name="activity_id"\r\n\r\n{id}\r\n"#)),
                ]))
                .with_body(r#"{"success":true,"points_awarded":10,"new_token_balance":60,"new_week_points":110}"#)
                .expect(1)
                .create(),
        );
    }
    mocks.push(
        server
            .mock("POST", "/api/record_activity.php")
            .match_body(mockito::Matcher::AllOf(vec![
                mockito::Matcher::Regex(r#"(?s)name="action"\r\n\r\nclaim\r\n"#.into()),
                mockito::Matcher::Regex(r#"(?s)name="activity_id"\r\n\r\n3\r\n"#.into()),
            ]))
            .with_body(r#"{"success":false,"message":"Reward already claimed"}"#)
            .expect(1)
            .create(),
    );
    mocks.push(
        server
            .mock("POST", "/api/record_activity.php")
            .match_body(mockito::Matcher::AllOf(vec![
                mockito::Matcher::Regex(r#"(?s)name="action"\r\n\r\nstart_link\r\n"#.into()),
                mockito::Matcher::Regex(r#"(?s)name="activity_id"\r\n\r\n4\r\n"#.into()),
            ]))
            .with_body(r#"{"success":false,"message":"Task unavailable"}"#)
            .expect(1)
            .create(),
    );

    let mut game = GameSession::new(&format!("{}/index.php", server.url())).unwrap();
    let mut waits = Vec::new();
    let mut seen = Vec::new();
    game.claim_at(
        &[1, 2, 3, 4],
        &format!("{}/api", server.url()),
        &mut |item| seen.push(item["id"].as_u64().unwrap()),
        &mut |id, delay| {
            waits.push((id, delay));
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(seen, vec![1, 2, 3, 4]);
    assert_eq!(
        waits,
        vec![(1, Duration::from_secs(15)), (2, Duration::from_secs(15)),]
    );
    for m in mocks {
        m.assert();
    }
}

#[test]
fn already_claimed_keeps_balance_but_unknown_success_invalidates_it() {
    let mut server = mockito::Server::new();
    let page = server
        .mock("GET", "/index.php")
        .with_body(boot_html("csrf", 50, Some("key"), "[]"))
        .expect(1)
        .create();
    let mut game = GameSession::new(&format!("{}/index.php", server.url())).unwrap();
    for (body, expected) in [
        (
            r#"{"success":false,"message":"Task already completed today"}"#,
            Some(50),
        ),
        (
            r#"{"success":false,"error":"Reward already claimed"}"#,
            Some(50),
        ),
        (r#"{"success":true}"#, None),
    ] {
        let request = server
            .mock("POST", "/api/record_activity.php")
            .with_body(body)
            .expect(1)
            .create();
        game.claim_at(
            &[22],
            &format!("{}/api", server.url()),
            &mut |_| (),
            &mut |_, _| Ok(()),
        )
        .unwrap();
        assert_eq!(game.tokens, expected);
        request.assert();
        request.remove();
    }
    page.assert();
}

#[test]
fn reads_bootstrap_balance_including_zero_and_grouped_numbers() {
    for (text, expected) in [("0", 0), ("85", 85), ("1,250", 1250)] {
        let document = Html::parse_document(&format!("<span id='hud-token-val'>{text}</span>"));
        assert_eq!(token_balance(&document), Some(expected));
    }
    assert_eq!(token_balance(&Html::parse_document("")), None);

    let mut server = mockito::Server::new();
    let page = server
        .mock("GET", "/index.php")
        .with_body(
            r#"<script>window.__INITIAL_STATE__ = {"csrfToken":"csrf","costs":{"spin":15,"scratch":"15","math":15,"runner":15},"stats":{"game_tokens":45},"challenges":[]};</script>"#,
        )
        .expect(1)
        .create();
    let game = GameSession::new(&format!("{}/index.php", server.url())).unwrap();
    assert_eq!(game.game_cost("spin"), 15);
    assert_eq!(game.game_cost("scratch"), 15);
    assert_eq!(game.game_cost("math"), 15);
    assert_eq!(game.runner_cost(), 15);
    page.assert();
}

#[test]
fn check_in_uses_signed_request_and_preserves_already_checked_in() {
    let mut server = mockito::Server::new();
    let page = server
        .mock("GET", "/index.php")
        .with_header("set-cookie", "PHPSESSID=test-session; Path=/; HttpOnly")
        .with_body(boot_html("fresh-token", 105, Some("key-ci"), "[]"))
        .expect(1)
        .create();
    let claim = server
        .mock("POST", "/api/checkin.php")
        .match_header("cookie", "PHPSESSID=test-session")
        .match_header("x-csrf-token", "fresh-token")
        .match_body(mockito::Matcher::Regex(
            r#"(?s)name="csrf_token".*fresh-token"#.into(),
        ))
        .with_body(r#"{"success":false,"message":"Already checked in today"}"#)
        .expect(1)
        .create();
    let mut game = GameSession::new(&format!("{}/index.php", server.url())).unwrap();
    let response = game
        .claim_at(
            &[],
            &format!("{}/api", server.url()),
            &mut |_| panic!("Daily check-in must not emit task output"),
            &mut |_, _| panic!("Daily check-in must not wait"),
        )
        .unwrap();
    assert_eq!(response["message"], "Already checked in today");
    assert!(already_checked_in(&serde_json::json!({
        "success": false,
        "message": "You have already claimed today's reward. Come back tomorrow!"
    })));
    page.assert();
    claim.assert();
}
