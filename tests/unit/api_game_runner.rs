use super::*;
use crate::api::check_in::GameSession;

fn make_session(server: &mut mockito::Server) -> (GameSession, mockito::Mock) {
    let page = server
        .mock("GET", "/index.php")
        .with_header("set-cookie", "PHPSESSID=runner; Path=/")
        .with_body(
            r#"<script>window.__INITIAL_STATE__ = {"csrfToken":"csrf","attest":{"seed":"s","difficulty":2,"attested":true,"signKey":"runner-key"},"costs":{"runner":20},"stats":{"game_tokens":100},"challenges":[]};</script>"#,
        )
        .expect(1)
        .create();
    let session = GameSession::new(&format!("{}/index.php", server.url())).unwrap();
    (session, page)
}

#[test]
fn physics_matches_captured_har_segments_bit_for_bit() {
    let captured = [
        (
            0,
            3_873_199_940,
            vec![78, 158, 233, 308, 380, 444, 512],
            5,
            false,
            600,
        ),
        (
            1,
            1_215_127_753,
            vec![680, 751, 830, 895, 956, 1026, 1096],
            3,
            false,
            1200,
        ),
        (
            2,
            3_893_685_936,
            vec![1269, 1349, 1418, 1487, 1558, 1626, 1705],
            5,
            false,
            1800,
        ),
        (
            3,
            9_738_840,
            vec![1869, 1933, 2009, 2068, 2136, 2199, 2269, 2345],
            4,
            false,
            2400,
        ),
        (
            4,
            2_456_177_478,
            vec![2463, 2516, 2580, 2635, 2698, 2759, 2812, 2880],
            2,
            false,
            3000,
        ),
        (
            5,
            4_103_463_831,
            vec![3063, 3124, 3193, 3242, 3307, 3376, 3420],
            2,
            true,
            3448,
        ),
    ];

    let mut h = 0;
    let mut vy = 0;
    let mut lives = 1;
    let mut invuln = 0;
    let mut total_coins = 0;

    for (seg_idx, seed, jumps, expected_coins, expected_crashed, expected_end_tick) in captured {
        let sim = simulate_segment(seg_idx, seed, SEGMENT_TICKS, &jumps, h, vy, lives, invuln);
        assert!(sim.valid);
        assert_eq!(sim.coins_collected, expected_coins);
        assert_eq!(sim.crashed, expected_crashed);
        assert_eq!(sim.end_tick, expected_end_tick);
        total_coins += sim.coins_collected;
        h = sim.carry_h;
        vy = sim.carry_vy;
        lives = sim.carry_lives;
        invuln = sim.carry_invuln;
    }
    assert_eq!(total_coins, 21);
}

#[test]
fn planner_completes_random_full_sprints_without_crashing() {
    let mut rng = 0x1234_5678_u32;
    for _run in 0..10 {
        let mut h = 0;
        let mut vy = 0;
        let mut lives = 1;
        let mut invuln = 0;
        let mut total_coins = 0;
        let mut total_bonus = 0;

        for seg_idx in 0..TOTAL_SEGMENTS {
            rng = next_u32(rng);
            let jumps = plan_segment_jumps(seg_idx, rng, SEGMENT_TICKS, h, vy, lives, invuln);
            assert!(jumps.len() <= MAX_JUMPS_PER_SEGMENT);
            let sim = simulate_segment(seg_idx, rng, SEGMENT_TICKS, &jumps, h, vy, lives, invuln);
            assert!(sim.valid);
            assert!(
                !sim.crashed,
                "crashed at seg {seg_idx} tick {}",
                sim.end_tick
            );
            assert_eq!(sim.carry_h, 0);
            total_coins += sim.coins_collected;
            total_bonus += sim.bonus_collected;
            h = sim.carry_h;
            vy = sim.carry_vy;
            lives = sim.carry_lives;
            invuln = sim.carry_invuln;
        }
        assert!(
            total_coins >= 30,
            "expected planner to collect coins, got {total_coins}"
        );
        assert!(
            total_bonus >= 3,
            "expected planner to collect bonus orbs, got {total_bonus}"
        );
    }
}

fn multipart_field<'a>(body: &'a str, name: &str) -> Option<&'a str> {
    let marker = format!("name=\"{name}\"\r\n\r\n");
    let start = body.find(&marker)? + marker.len();
    let rest = &body[start..];
    let end = rest.find("\r\n--")?;
    Some(&rest[..end])
}

#[test]
fn runner_play_streams_all_12_segments_and_updates_tokens() {
    let mut server = mockito::Server::new();
    let (mut session, page) = make_session(&mut server);
    assert_eq!(session.runner_cost(), 20);

    let step = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let observed = step.clone();
    let request = server
        .mock("POST", "/api/runner_play.php")
        .match_header("cookie", "PHPSESSID=runner")
        .match_header("x-csrf-token", "csrf")
        .match_header(
            "x-req-sig",
            mockito::Matcher::Regex(r"^[0-9a-f]{64}$".into()),
        )
        .with_body_from_request(move |req| {
            let body = String::from_utf8_lossy(req.body().unwrap());
            let idx = observed.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let action = multipart_field(&body, "action").unwrap();
            let value = if idx == 0 {
                assert_eq!(action, "start");
                json!({
                    "success": true,
                    "round_token": "round-1",
                    "checkpoint_token": "ckpt-0",
                    "seg_index": 0,
                    "seg_seed": 3_873_199_940_u64,
                    "cost": 20,
                    "config": {
                        "tick_rate": 60,
                        "segment_ticks": 600,
                        "total_segments": 12,
                        "max_xp": 500,
                        "finish_bonus": 140
                    },
                    "stats": { "game_tokens": 80, "weekly_points": 100 }
                })
            } else if idx < 12 {
                assert_eq!(action, "checkpoint");
                let seg_index: u32 = multipart_field(&body, "seg_index")
                    .unwrap()
                    .parse()
                    .unwrap();
                assert_eq!(seg_index as usize, idx - 1);
                assert_eq!(multipart_field(&body, "round_token").unwrap(), "round-1");
                assert_eq!(
                    multipart_field(&body, "checkpoint_token").unwrap(),
                    format!("ckpt-{}", idx - 1)
                );
                let jumps: Vec<u32> =
                    serde_json::from_str(multipart_field(&body, "jumps").unwrap()).unwrap();
                assert!(!jumps.is_empty());
                let telemetry: Value =
                    serde_json::from_str(multipart_field(&body, "telemetry").unwrap()).unwrap();
                assert_eq!(telemetry["untrusted"], 0);
                assert!(telemetry["events"].as_u64().unwrap() >= jumps.len() as u64);
                json!({
                    "success": true,
                    "crashed": false,
                    "next_seg_index": idx,
                    "seg_seed": 1_215_127_753_u64 + idx as u64,
                    "checkpoint_token": format!("ckpt-{idx}"),
                    "verified_coins": idx * 4,
                    "verified_bonus": 0,
                    "lives": 1
                })
            } else {
                assert_eq!(action, "finish");
                assert_eq!(multipart_field(&body, "seg_index").unwrap(), "11");
                assert_eq!(multipart_field(&body, "end_tick").unwrap(), "7200");
                assert_eq!(
                    multipart_field(&body, "checkpoint_token").unwrap(),
                    "ckpt-11"
                );
                json!({
                    "success": true,
                    "cleared_finish": true,
                    "xp_earned": 500,
                    "total_coins": 48,
                    "total_bonus": 5,
                    "verified_ticks": 7200,
                    "stats": { "game_tokens": 80, "weekly_points": 600 }
                })
            };
            value.to_string().into_bytes()
        })
        .expect(13)
        .create();

    let mut segments = Vec::new();
    let mut waits = Vec::new();
    let result = play(
        &mut session,
        &format!("{}/api/runner_play.php", server.url()),
        &mut |item| {
            segments.push((
                item["zone"].as_u64().unwrap(),
                item["total_zones"].as_u64().unwrap(),
                item["ticks"].as_u64().unwrap(),
            ));
        },
        &mut |zone, total, delay| {
            waits.push((zone, total, delay));
            Ok(())
        },
    )
    .unwrap();

    assert_eq!(result["cleared_finish"], true);
    assert_eq!(result["xp_earned"], 500);
    assert_eq!(session.tokens, Some(80));
    assert_eq!(segments.len(), 12);
    assert_eq!(segments[0], (1, 12, 600));
    assert_eq!(segments[11], (12, 12, 7200));
    assert_eq!(waits.len(), 12);
    assert_eq!(waits[0], (1, 12, Duration::from_secs(10)));
    assert_eq!(waits[11], (12, 12, Duration::from_secs(10)));
    page.assert();
    request.assert();
}

#[test]
fn runner_rejects_failed_start_without_retrying() {
    let mut server = mockito::Server::new();
    let (mut session, page) = make_session(&mut server);
    let start = server
        .mock("POST", "/api/runner_play.php")
        .with_body(r#"{"success":false,"error":"Insufficient tokens"}"#)
        .expect(1)
        .create();

    let err = play(
        &mut session,
        &format!("{}/api/runner_play.php", server.url()),
        &mut |_| panic!("Must not emit segments"),
        &mut |_, _, _| panic!("Must not wait"),
    )
    .unwrap_err();
    assert!(matches!(err, Error::CheckIn { .. }));
    page.assert();
    start.assert();
}
