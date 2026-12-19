#!/usr/bin/env python3
"""Unit tests for automation/midnight_subscribe.py and automation/setup.py."""

from datetime import datetime, timezone
import base64
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import midnight_subscribe as ms
import setup as setup_mod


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

    def test_single_secret_cache_round_trip_and_auto_reset_on_new_seed(self):
        seed_1 = '{"active":"9800000001","accounts":[{"msisdn":"9800000001","device_id":"d1","access_token":"a1","refresh_token":"r1"}]}'
        with tempfile.TemporaryDirectory() as tmp:
            state = Path(tmp) / "session.enc"
            loaded, key = ms.load_session_with_cache(seed_1, state)
            self.assertEqual(loaded["accounts"][0]["refresh_token"], "r1")

            loaded["accounts"][0]["refresh_token"] = "r2_rotated"
            ms.save_session_to_cache(loaded, key, state)
            self.assertNotIn("r2_rotated", state.read_text(encoding="utf-8"))

            reloaded, _ = ms.load_session_with_cache(seed_1, state)
            self.assertEqual(reloaded["accounts"][0]["refresh_token"], "r2_rotated")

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
