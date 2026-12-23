#!/usr/bin/env python3
"""Unit and end-to-end mocked tests for automation/midnight_subscribe.py and automation/setup.py."""

from datetime import datetime, timedelta, timezone
import base64
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import midnight_subscribe as ms
import setup as setup_mod


class _FakeResponse:
    def __init__(self, status: int, body: str):
        self.status = status
        self._raw = body.encode("utf-8")

    def read(self) -> bytes:
        return self._raw


class _FakeHTTPSConnection:
    def __init__(self, responses: list[tuple[int, str]], sent_log: list[tuple[str, str]]):
        self._responses = responses
        self._sent_log = sent_log
        self.sock = None

    def request(self, method: str, path: str, body=None, headers=None):
        self._sent_log.append((method, path))

    def getresponse(self):
        if self._sent_log and self._sent_log[-1][0] == "HEAD":
            return _FakeResponse(200, "")
        status, body = self._responses.pop(0)
        return _FakeResponse(status, body)

    def close(self):
        pass


class MidnightSubscribeTests(unittest.TestCase):
    def test_target_resolution_for_pre_and_post_midnight_kathmandu(self):
        pre = datetime(2026, 12, 16, 23, 55, 0, tzinfo=ms.NPT).timestamp()
        t_pre = ms.resolve_target_npt(pre, immediate=False, target_hhmm="00:00")
        self.assertEqual((t_pre.year, t_pre.month, t_pre.day), (2026, 12, 17))
        self.assertEqual((t_pre.hour, t_pre.minute, t_pre.second), (0, 0, 1))
        self.assertEqual(t_pre.microsecond, 25_000)

        post = datetime(2026, 12, 17, 0, 0, 4, tzinfo=ms.NPT).timestamp()
        t_post = ms.resolve_target_npt(post, immediate=False, target_hhmm="00:00")
        self.assertEqual((t_post.year, t_post.month, t_post.day), (2026, 12, 17))
        self.assertEqual((t_post.hour, t_post.minute, t_post.second), (0, 0, 1))

        am_pre = datetime(2026, 12, 17, 2, 50, 0, tzinfo=ms.NPT).timestamp()
        t_am = ms.resolve_target_npt(am_pre, immediate=False, target_hhmm="02:55")
        self.assertEqual((t_am.year, t_am.month, t_am.day), (2026, 12, 17))
        self.assertEqual((t_am.hour, t_am.minute, t_am.second), (2, 55, 1))
        self.assertEqual(t_am.microsecond, 25_000)

    def test_rolling_plus_one_second_target_and_missed_day_reset(self):
        # Day 1 succeeded at 2026-12-23T00:00:01.047 -> Day 2 should target 2026-12-24 00:00:02.047
        session = {
            "active": "9800000001",
            "accounts": [{"msisdn": "9800000001"}],
            "automation": {"last_subscribe_server_ts": "2026-12-23T00:00:01.047"},
        }
        day2_now = datetime(2026, 12, 23, 23, 55, 0, tzinfo=ms.NPT).timestamp()
        target, reason = ms.resolve_effective_target(
            day2_now, immediate=False, target_hhmm="00:00", explicit_target=False, session=session
        )
        self.assertEqual(
            (target.year, target.month, target.day, target.hour, target.minute, target.second, target.microsecond),
            (2026, 12, 24, 0, 0, 2, 47_000),
        )
        self.assertIn("rolling(+1s", reason)

        # Day 2 succeeded at 00:00:02.080 -> Day 3 targets 00:00:03.080
        session["automation"]["last_subscribe_server_ts"] = "2026-12-24T00:00:02.080"
        day3_now = datetime(2026, 12, 24, 23, 55, 0, tzinfo=ms.NPT).timestamp()
        target3, _ = ms.resolve_effective_target(
            day3_now, immediate=False, target_hhmm="00:00", explicit_target=False, session=session
        )
        self.assertEqual(
            (target3.year, target3.month, target3.day, target3.hour, target3.minute, target3.second, target3.microsecond),
            (2026, 12, 25, 0, 0, 3, 80_000),
        )

        # Missed Day 3 -> on Day 4 (Dec 25 23:55 -> Dec 26 00:00), >24h elapsed so reset to 00:00:01.025
        day4_now = datetime(2026, 12, 25, 23, 55, 0, tzinfo=ms.NPT).timestamp()
        target4, reason4 = ms.resolve_effective_target(
            day4_now, immediate=False, target_hhmm="00:00", explicit_target=False, session=session
        )
        self.assertEqual(
            (target4.year, target4.month, target4.day, target4.hour, target4.minute, target4.second, target4.microsecond),
            (2026, 12, 26, 0, 0, 1, 25_000),
        )
        self.assertIn("default_reset", reason4)

        # Explicit target_time override always takes precedence over saved timestamp
        target_ov, reason_ov = ms.resolve_effective_target(
            day3_now, immediate=False, target_hhmm="00:05:10", explicit_target=True, session=session
        )
        self.assertEqual((target_ov.hour, target_ov.minute, target_ov.second), (0, 5, 10))
        self.assertIn("explicit_override", reason_ov)

    def test_rtt_compensation_subtracts_steady_min_half_rtt_and_respects_cap(self):
        target = datetime(2026, 12, 17, 0, 0, 1, 25_000, tzinfo=ms.NPT)
        send_ts, half = ms.compute_compensated_send_time(target, [0.500, 0.220, 0.240, 0.250])
        self.assertAlmostEqual(half, 0.110, places=6)
        self.assertAlmostEqual(send_ts, target.timestamp() - 0.110, places=6)

        send_ts_cap, half_cap = ms.compute_compensated_send_time(target, [0.900, 0.800, 0.850])
        self.assertAlmostEqual(half_cap, ms.MAX_HALF_RTT_SECS, places=6)
        self.assertGreaterEqual(
            send_ts_cap,
            target.replace(second=0, microsecond=0).timestamp() + ms.MIN_SAFETY_AFTER_MIDNIGHT,
        )

        # Drifted target at 00:01:00.100 must NOT be clamped forward by the 00:00:00.700 midnight floor
        drifted = datetime(2026, 12, 17, 0, 1, 0, 100_000, tzinfo=ms.NPT)
        send_drifted, half_drifted = ms.compute_compensated_send_time(drifted, [0.500, 0.260, 0.280])
        self.assertAlmostEqual(half_drifted, 0.130, places=6)
        self.assertAlmostEqual(send_drifted, drifted.timestamp() - 0.130, places=6)

    def test_duplicate_and_already_subscribed_retry_classification(self):
        psu2003 = json.dumps(
            {
                "responseHeader": {
                    "responseCode": "07",
                    "responseDescDisplay": "PSU2003",
                    "responseDesc": "The product has been already subscribed",
                    "timestamp": "2026-12-23T00:00:01.043",
                },
                "productSubscriptionSummaryResponse": {"product": "5021027", "status": "error"},
            }
        )
        bil2006_dup = json.dumps(
            {
                "responseHeader": {
                    "responseCode": "08",
                    "responseDescDisplay": "BIL2006",
                    "responseDesc": "Duplicate subscription request. Please wait before retrying.",
                    "timestamp": "2026-12-23T00:00:07.962",
                },
                "productSubscriptionSummaryResponse": {"product": "5021027", "status": "error"},
            }
        )
        self.assertTrue(ms.is_duplicate_or_already_subscribed(400, psu2003))
        self.assertTrue(ms.is_duplicate_or_already_subscribed(400, bil2006_dup))
        self.assertEqual(ms.choose_retry_wait(400, psu2003, 1), ("already_subscribed_or_duplicate", 121.0))
        self.assertEqual(ms.choose_retry_wait(400, bil2006_dup, 4), ("already_subscribed_or_duplicate", 121.0))

        # Transient 5xx or 401 should use fast progressive retry, not 121s
        self.assertFalse(ms.is_duplicate_or_already_subscribed(502, "Bad Gateway"))
        self.assertEqual(ms.choose_retry_wait(502, "Bad Gateway", 1), ("transient_error", 5.0))
        self.assertEqual(ms.choose_retry_wait(502, "Bad Gateway", 3), ("transient_error", 15.0))
        self.assertFalse(ms.is_duplicate_or_already_subscribed(401, '{"responseHeader":{"responseCode":"07"}}'))

    def test_single_secret_cache_round_trip_and_auto_reset_on_new_seed(self):
        seed_1 = '{"active":"9800000001","accounts":[{"msisdn":"9800000001","device_id":"d1","access_token":"a1","refresh_token":"r1"}]}'
        with tempfile.TemporaryDirectory() as tmp:
            state = Path(tmp) / "session.enc"
            loaded, key = ms.load_session_with_cache(seed_1, state)
            self.assertEqual(loaded["accounts"][0]["refresh_token"], "r1")

            loaded["accounts"][0]["refresh_token"] = "r2_rotated"
            loaded["automation"] = {"last_subscribe_server_ts": "2026-12-23T00:00:01.047"}
            ms.save_session_to_cache(loaded, key, state)
            self.assertNotIn("r2_rotated", state.read_text(encoding="utf-8"))

            reloaded, _ = ms.load_session_with_cache(seed_1, state)
            self.assertEqual(reloaded["accounts"][0]["refresh_token"], "r2_rotated")
            self.assertEqual(reloaded["automation"]["last_subscribe_server_ts"], "2026-12-23T00:00:01.047")

            seed_2 = '{"active":"9800000001","accounts":[{"msisdn":"9800000001","device_id":"d2","access_token":"a_new","refresh_token":"r_new"}]}'
            reset, _ = ms.load_session_with_cache(seed_2, state)
            self.assertEqual(reset["accounts"][0]["refresh_token"], "r_new")

    def test_invalid_cache_encoding_falls_back_to_seed(self):
        seed = '{"active":"98","accounts":[{"msisdn":"98"}]}'
        expected = (json.loads(seed), ms.derive_cache_key(seed))
        with tempfile.TemporaryDirectory() as tmp:
            state = Path(tmp) / "session.enc"
            state.write_bytes(b"cached")
            with patch.object(ms.subprocess, "run") as run:
                run.return_value.returncode = 0
                run.return_value.stdout = b"\xbf"
                self.assertEqual(ms.load_session_with_cache(seed, state), expected)

            state.write_bytes(b"\xff")
            self.assertEqual(ms.load_session_with_cache(seed, state), expected)

    def test_cli_session_export_and_sync_preserves_automation_metadata(self):
        session = {
            "active": "9800000001",
            "accounts": [
                {
                    "msisdn": "9800000001",
                    "device_id": "dev-1",
                    "access_token": "tok-1",
                    "refresh_token": "ref-1",
                    "authenticated_at": "2026-12-20T00:00:00Z",
                }
            ],
            "automation": {"last_subscribe_server_ts": "2026-12-23T00:00:01.047"},
        }
        with tempfile.TemporaryDirectory() as tmp:
            cfg_root = Path(tmp) / "xdg"
            exported = ms.export_cli_session(session, cfg_root)
            self.assertTrue(exported.is_file())
            exported_json = json.loads(exported.read_text(encoding="utf-8"))
            self.assertNotIn("automation", exported_json)
            self.assertEqual(exported_json["active"], "9800000001")

            # Simulate `ncell` CLI rotating access/refresh tokens during the game script
            exported_json["accounts"][0]["access_token"] = "tok-2-rotated"
            exported_json["accounts"][0]["refresh_token"] = "ref-2-rotated"
            exported.write_text(json.dumps(exported_json), encoding="utf-8")

            found, changed = ms.sync_cli_session_back(session, cfg_root)
            self.assertTrue(found)
            self.assertTrue(changed)
            self.assertEqual(session["accounts"][0]["access_token"], "tok-2-rotated")
            self.assertEqual(session["accounts"][0]["refresh_token"], "ref-2-rotated")
            self.assertEqual(session["automation"]["last_subscribe_server_ts"], "2026-12-23T00:00:01.047")
            self.assertFalse((cfg_root / "ncell-cli").exists())

    def test_end_to_end_retries_121s_proactive_refresh_and_rolling_persistence(self):
        seed_obj = {
            "active": "9800000001",
            "accounts": [
                {
                    "msisdn": "9800000001",
                    "device_id": "dev-1",
                    "access_token": "tok-0",
                    "refresh_token": "ref-0",
                    "authenticated_at": "2026-12-20T00:00:00Z",
                }
            ],
        }
        seed_json = json.dumps(seed_obj, separators=(",", ":"))

        psu2003 = json.dumps(
            {
                "responseHeader": {
                    "responseCode": "07",
                    "responseDescDisplay": "PSU2003",
                    "responseDesc": "The product has been already subscribed",
                    "timestamp": "2026-12-23T00:00:01.043",
                },
                "productSubscriptionSummaryResponse": {"product": "5021027", "status": "error"},
            }
        )
        bil2006 = json.dumps(
            {
                "responseHeader": {
                    "responseCode": "08",
                    "responseDescDisplay": "BIL2006",
                    "responseDesc": "Duplicate subscription request. Please wait before retrying.",
                    "timestamp": "2026-12-23T00:02:02.110",
                },
                "productSubscriptionSummaryResponse": {"product": "5021027", "status": "error"},
            }
        )
        bil1000 = json.dumps(
            {
                "responseHeader": {
                    "responseCode": "00",
                    "responseDescDisplay": "BIL1000",
                    "responseDesc": "Product Subscription success",
                    "timestamp": "2026-12-23T00:04:03.250",
                },
                "productSubscriptionSummaryResponse": {
                    "product": "5021027",
                    "status": "success",
                    "finalChargedAmount": 0.0,
                },
            }
        )

        # Fake monotonic/wall clock that jumps cleanly whenever sleep_until is called
        clock = [datetime(2026, 12, 22, 23, 55, 0, tzinfo=ms.NPT).timestamp()]
        sleep_targets: list[float] = []
        sent_log: list[tuple[str, str]] = []
        responses = [(400, psu2003), (400, bil2006), (200, bil1000)]
        refresh_calls = [0]

        def fake_time():
            return clock[0]

        def fake_sleep_until(ts: float):
            sleep_targets.append(ts - clock[0])
            if ts > clock[0]:
                clock[0] = ts

        def fake_refresh(session: dict) -> dict:
            refresh_calls[0] += 1
            acc = ms.active_account(session)
            acc["access_token"] = f"tok-{refresh_calls[0]}"
            acc["refresh_token"] = f"ref-{refresh_calls[0]}"
            # Give a short 180s TTL on refresh #1 to prove proactive refresh fires during 121s retries
            ttl = 180 if refresh_calls[0] == 1 else 900
            exp_dt = datetime.fromtimestamp(clock[0] + ttl, tz=timezone.utc)
            acc["access_token_expires_at"] = exp_dt.isoformat()
            return session

        with tempfile.TemporaryDirectory() as tmp:
            state_file = Path(tmp) / "session.enc"
            export_dir = Path(tmp) / "xdg"
            env = {
                "NCELL_SESSION": seed_json,
                "NCELL_TARGET_TIME": "00:00",
                "NCELL_TARGET_TIME_INPUT": "",
                "NCELL_EXPORT_SESSION_DIR": str(export_dir),
                "IMMEDIATE": "false",
                "DRY_RUN": "false",
            }
            with (
                patch.dict(os.environ, env, clear=False),
                patch.object(ms, "STATE_FILE", state_file),
                patch.object(ms.time, "time", side_effect=fake_time),
                patch.object(ms.time, "sleep", return_value=None),
                patch.object(ms, "sleep_until", side_effect=fake_sleep_until),
                patch.object(ms, "refresh_ncell_session", side_effect=fake_refresh),
                patch.object(ms, "open_tcp_tls", side_effect=lambda: _FakeHTTPSConnection(responses, sent_log)),
                patch.object(ms, "measure_warm_rtts", return_value=[0.30, 0.24, 0.25, 0.24]),
            ):
                rc = ms.main([])
                self.assertEqual(rc, 0)

                # Verify 3 POST /subscribe attempts ran and proactive mid-retry token refresh fired
                post_count = sum(1 for m, _ in sent_log if m == "POST")
                self.assertEqual(post_count, 3)
                self.assertGreaterEqual(refresh_calls[0], 2)

                # Verify encrypted state saved `serverTimestamp` and Day 2 resolves +1s
                saved, _ = ms.load_session_with_cache(seed_json, state_file)
                self.assertEqual(saved["automation"]["last_subscribe_server_ts"], "2026-12-23T00:04:03.250")
                next_day_now = datetime(2026, 12, 23, 23, 55, 0, tzinfo=ms.NPT).timestamp()
                next_target, _ = ms.resolve_effective_target(
                    next_day_now, immediate=False, target_hhmm="00:00", explicit_target=False, session=saved
                )
                self.assertEqual(
                    (next_target.year, next_target.month, next_target.day, next_target.hour, next_target.minute, next_target.second, next_target.microsecond),
                    (2026, 12, 24, 0, 4, 4, 250_000),
                )

                # Verify CLI session was exported cleanly and `--sync-session` merges rotated tokens + deletes temp
                exported = export_dir / "ncell-cli" / "session.json"
                self.assertTrue(exported.is_file())
                cli_data = json.loads(exported.read_text(encoding="utf-8"))
                cli_data["accounts"][0]["refresh_token"] = "ref-from-game-cli"
                exported.write_text(json.dumps(cli_data), encoding="utf-8")

                rc_sync = ms.main(["--sync-session"])
                self.assertEqual(rc_sync, 0)
                self.assertFalse((export_dir / "ncell-cli").exists())
                final_state, _ = ms.load_session_with_cache(seed_json, state_file)
                self.assertEqual(final_state["accounts"][0]["refresh_token"], "ref-from-game-cli")
                self.assertEqual(final_state["automation"]["last_subscribe_server_ts"], "2026-12-23T00:04:03.250")

    def test_builtin_plan_and_safe_response_summary(self):
        body, headers = ms.build_subscribe_payload(
            {"msisdn": "98", "device_id": "dev-1", "access_token": "tok"},
            ms.datetime(2026, 12, 17, 0, 0, 1, tzinfo=ms.NPT),
        )
        parsed = json.loads(body.decode("utf-8"))
        req = parsed["productSubscriptionSummaryRequest"]
        self.assertEqual(req["subscriptionCode"], "5021027")
        self.assertEqual(req["productName"], "FREE 100MB_NcellApp")
        self.assertEqual(req["productPrice"], "0.00")
        self.assertEqual(headers["Authorization"], "Bearer tok")
        raw = json.dumps(
            {
                "responseHeader": {
                    "responseCode": "00",
                    "responseDescDisplay": "BIL1000",
                    "responseDesc": "Product Subscription success",
                    "timestamp": "2026-12-17T00:00:01.045",
                },
                "productSubscriptionSummaryResponse": {
                    "product": "5021027",
                    "status": "success",
                    "finalChargedAmount": 0.0,
                },
            }
        )
        summary = ms.safe_response_summary(raw)
        self.assertIn("BIL1000", summary)
        self.assertIn("2026-12-17T00:00:01.045", summary)
        self.assertTrue(ms.is_subscribe_success(200, raw))
        self.assertEqual(
            [ms.retry_wait_secs(i) for i in range(1, ms.DEFAULT_MAX_RETRIES + 1)],
            [5.0, 10.0, 15.0, 20.0, 25.0, 30.0, 35.0, 40.0, 45.0, 50.0],
        )
        self.assertFalse(
            ms.is_subscribe_success(
                400,
                '{"responseHeader":{"responseCode":"07","responseDescDisplay":"PSU2003"},"productSubscriptionSummaryResponse":{"status":"error"}}',
            )
        )
        self.assertFalse(
            ms.is_subscribe_success(
                200,
                '{"responseHeader":{"responseCode":"07","responseDescDisplay":"PSU2001"},"productSubscriptionSummaryResponse":{"status":"error"}}',
            )
        )

    def test_game_ncell_script_exists_and_has_all_8_steps(self):
        script_path = Path(__file__).resolve().parent / "game.ncell"
        self.assertTrue(script_path.is_file())
        cmds = [
            line.strip()
            for line in script_path.read_text(encoding="utf-8").splitlines()
            if line.strip() and not line.strip().startswith("#")
        ]
        self.assertEqual(
            cmds,
            [
                "ncell game check-in",
                "ncell game claim-task 1,2,3,4,5,6,7,8,28,29",
                "ncell game runner --count all",
                "ncell game claim-task all",
                "ncell game runner --count all",
                "ncell game claim-task all",
                "ncell game status",
                "ncell game ranks",
            ],
        )

    def test_setup_number_normalization_and_session_builder(self):
        self.assertEqual(setup_mod.normalize_number("+977 980-000-0001"), "9800000001")
        self.assertEqual(setup_mod.normalize_number("9812345678"), "9812345678")
        with self.assertRaises(ValueError):
            setup_mod.normalize_number("12345")

        now = datetime(2026, 12, 17, 0, 0, 0, tzinfo=timezone.utc)
        session = setup_mod.build_session_json(
            "9800000001",
            "0123456789abcdef",
            {"accessToken": "tok", "refreshToken": "ref", "expiresIn": 900},
            now_utc=now,
        )
        self.assertEqual(session["active"], "9800000001")
        acc = session["accounts"][0]
        self.assertEqual(acc["device_id"], "0123456789abcdef")
        self.assertEqual(acc["refresh_token"], "ref")
        self.assertTrue(acc["access_token_expires_at"].startswith("2026-12-17T00:15:00"))

        curl_cmd = setup_mod.build_cronjob_curl("alice/ncell-cli", "github_pat_test123")
        self.assertIn(
            "https://api.github.com/repos/alice/ncell-cli/actions/workflows/midnight-subscribe.yml/dispatches",
            curl_cmd,
        )
        self.assertIn("Authorization: Bearer github_pat_test123", curl_cmd)
        self.assertIn('{"ref":"main"}', curl_cmd)

    def test_pure_python_github_secret_sealed_box_and_repo_parsing(self):
        self.assertEqual(
            setup_mod.parse_github_repo("https://github.com/alice/ncell-cli.git"),
            "alice/ncell-cli",
        )
        self.assertEqual(
            setup_mod.parse_github_repo("git@github.com:alice/ncell-cli.git"),
            "alice/ncell-cli",
        )
        self.assertEqual(setup_mod.parse_github_repo("alice/ncell-cli"), "alice/ncell-cli")

        # Verify pure-Python X25519 + XSalsa20-Poly1305 sealed box structure (and PyNaCl round-trip if available)
        secret_text = '{"active":"9800000001","accounts":[{"msisdn":"9800000001","refresh_token":"rt"}]}'
        try:
            from nacl.public import PrivateKey, SealedBox

            sk = PrivateKey.generate()
            pk_b64 = base64.b64encode(bytes(sk.public_key)).decode("ascii")
            enc_b64 = setup_mod.encrypt_github_secret(secret_text, pk_b64)
            decrypted = SealedBox(sk).decrypt(base64.b64decode(enc_b64))
            self.assertEqual(decrypted.decode("utf-8"), secret_text)
        except ImportError:
            pk_b64 = base64.b64encode(setup_mod._x25519(os.urandom(32), setup_mod._CURVE25519_BASE_U)).decode("ascii")
            enc_1 = base64.b64decode(setup_mod.encrypt_github_secret(secret_text, pk_b64))
            enc_2 = base64.b64decode(setup_mod.encrypt_github_secret(secret_text, pk_b64))
            self.assertEqual(len(enc_1), 32 + 16 + len(secret_text.encode("utf-8")))
            self.assertNotEqual(enc_1[:32], enc_2[:32])


if __name__ == "__main__":
    unittest.main()
