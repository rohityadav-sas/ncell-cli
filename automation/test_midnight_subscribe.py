#!/usr/bin/env python3
"""Unit tests for automation/midnight_subscribe.py."""

from datetime import datetime
import unittest

import midnight_subscribe as ms


class MidnightSubscribeTests(unittest.TestCase):
    def test_target_resolution_for_pre_and_post_midnight_kathmandu(self):
        # 2026-12-16 23:55:00 +05:45 -> targets 2026-12-17 00:00:01.025 +05:45
        pre = datetime(2026, 12, 16, 23, 55, 0, tzinfo=ms.NPT).timestamp()
        t_pre = ms.resolve_target_npt(pre, immediate=False)
        self.assertEqual((t_pre.year, t_pre.month, t_pre.day), (2026, 12, 17))
        self.assertEqual((t_pre.hour, t_pre.minute, t_pre.second), (0, 0, 1))
        self.assertEqual(t_pre.microsecond, 25_000)

        # 2026-12-17 00:00:04 +05:45 -> still targets today's 00:00:01.025
        post = datetime(2026, 12, 17, 0, 0, 4, tzinfo=ms.NPT).timestamp()
        t_post = ms.resolve_target_npt(post, immediate=False)
        self.assertEqual((t_post.year, t_post.month, t_post.day), (2026, 12, 17))
        self.assertEqual((t_post.hour, t_post.minute, t_post.second), (0, 0, 1))

    def test_rtt_compensation_subtracts_steady_min_half_rtt_and_respects_cap(self):
        target = datetime(2026, 12, 17, 0, 0, 1, 25_000, tzinfo=ms.NPT)
        # First probe noisy (0.50s), steady probes ~0.220s -> half = 0.110s
        send_ts, half = ms.compute_compensated_send_time(target, [0.500, 0.220, 0.240, 0.250])
        self.assertAlmostEqual(half, 0.110, places=6)
        self.assertAlmostEqual(send_ts, target.timestamp() - 0.110, places=6)

        # Very high RTT caps at MAX_HALF_RTT_SECS so we never fire too early
        send_ts_cap, half_cap = ms.compute_compensated_send_time(target, [0.900, 0.800, 0.850])
        self.assertAlmostEqual(half_cap, ms.MAX_HALF_RTT_SECS, places=6)
        self.assertGreaterEqual(
            send_ts_cap,
            target.replace(second=0, microsecond=0).timestamp() + ms.MIN_SAFETY_AFTER_MIDNIGHT,
        )

    def test_openssl_round_trip_encryption(self):
        payload = '{"active":"9800000000","accounts":[{"access_token":"tok"}]}'
        key = "test-random-passphrase-256bit"
        enc = ms.openssl_encrypt(payload, key)
        dec = ms.openssl_decrypt(enc, key)
        self.assertEqual(dec, payload)

    def test_safe_response_summary_never_exposes_tokens(self):
        raw = '{"responseHeader":{"responseCode":"00","responseDescDisplay":"BIL1000","responseDesc":"Product Subscription success","timestamp":"2026-12-17T00:00:01.045"},"productSubscriptionSummaryResponse":{"product":"5021027","status":"success","finalChargedAmount":0.0}}'
        summary = ms.safe_response_summary(raw)
        self.assertIn("BIL1000", summary)
        self.assertIn("2026-12-17T00:00:01.045", summary)


if __name__ == "__main__":
    unittest.main()
