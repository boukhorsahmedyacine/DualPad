#!/usr/bin/env python3
"""Deterministic regression tests for ContinuousCorrectnessMonitor in scripts/soak_test.py.

Pure Python 3 stdlib (unittest). Verifies that healthy mixed-output operation, intentional
transitions, counter resets, and unchanged/neutral inputs pass cleanly while frozen input,
frozen backend output, wrong backend/PID, keyboard fallback, failed reconnects, stale
generations, persistent queue growth, queue overflow, ghost controllers, stuck keys/buttons,
and mid-run freezes are all deterministically caught.
"""
import copy
import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from soak_test import ContinuousCorrectnessMonitor, DS4_PID_REV2


def make_neutral_report():
    return {
        "buttons": 0,
        "leftTrigger": 0,
        "rightTrigger": 0,
        "thumbLx": 0,
        "thumbLy": 0,
        "thumbRx": 0,
        "thumbRy": 0,
    }


def make_base_telemetry():
    return {
        "isMockHarness": True,
        "players": [
            {
                "slot": 1,
                "connected": True,
                "connectionState": "connected",
                "deviceId": "aa01",
                "settings": {"outputMode": "xbox"},
                "receivedPackets": 100,
                "acceptedPackets": 100,
                "dupPackets": 0,
                "oooPackets": 0,
                "keyboardReportsApplied": 0,
                "outputGen": 10,
                "report": make_neutral_report(),
                "output": {
                    "activePlugged": True,
                    "activeKind": "xbox",
                    "ds4ProductId": None,
                    "activeGeneration": 10,
                    "reportsSubmittedTotal": 100,
                    "xboxReportsSubmitted": 100,
                    "ds4ReportsSubmitted": 0,
                    "queueDepth": 0,
                    "queueOverflowDrops": 0,
                },
            },
            {
                "slot": 2,
                "connected": True,
                "connectionState": "connected",
                "deviceId": "bb02",
                "settings": {"outputMode": "ds4"},
                "receivedPackets": 100,
                "acceptedPackets": 100,
                "dupPackets": 0,
                "oooPackets": 0,
                "keyboardReportsApplied": 0,
                "outputGen": 10,
                "report": make_neutral_report(),
                "output": {
                    "activePlugged": True,
                    "activeKind": "ds4",
                    "ds4ProductId": DS4_PID_REV2,
                    "activeGeneration": 10,
                    "reportsSubmittedTotal": 100,
                    "xboxReportsSubmitted": 0,
                    "ds4ReportsSubmitted": 100,
                    "queueDepth": 0,
                    "queueOverflowDrops": 0,
                },
            },
            {
                "slot": 3,
                "connected": True,
                "connectionState": "connected",
                "deviceId": "cc03",
                "settings": {"outputMode": "keyboard"},
                "receivedPackets": 100,
                "acceptedPackets": 100,
                "dupPackets": 0,
                "oooPackets": 0,
                "keyboardReportsApplied": 100,
                "outputGen": 10,
                "report": make_neutral_report(),
                "output": {
                    "activePlugged": False,
                    "activeKind": None,
                    "ds4ProductId": None,
                    "activeGeneration": 10,
                    "reportsSubmittedTotal": 0,
                    "xboxReportsSubmitted": 0,
                    "ds4ReportsSubmitted": 0,
                    "queueDepth": 0,
                    "queueOverflowDrops": 0,
                },
            },
            {
                "slot": 4,
                "connected": True,
                "connectionState": "connected",
                "deviceId": "dd04",
                "settings": {"outputMode": "xbox"},
                "receivedPackets": 100,
                "acceptedPackets": 100,
                "dupPackets": 0,
                "oooPackets": 0,
                "keyboardReportsApplied": 0,
                "outputGen": 10,
                "report": make_neutral_report(),
                "output": {
                    "activePlugged": True,
                    "activeKind": "xbox",
                    "ds4ProductId": None,
                    "activeGeneration": 10,
                    "reportsSubmittedTotal": 100,
                    "xboxReportsSubmitted": 100,
                    "ds4ReportsSubmitted": 0,
                    "queueDepth": 0,
                    "queueOverflowDrops": 0,
                },
            },
        ],
        "keyboard": {
            "eventsSentTotal": 50,
            "keyDownCount": 25,
            "keyUpCount": 25,
            "osHeldKeys": [],
            "refcountHeld": [],
        },
    }


def advance_all(tel: dict, delta: int = 600, skip_in=(), skip_out=()):
    for p in tel["players"]:
        s = p["slot"]
        if not p["connected"]:
            continue
        if s not in skip_in:
            p["receivedPackets"] += delta
            p["acceptedPackets"] += delta
        if s not in skip_out:
            mode = p["settings"]["outputMode"]
            if mode == "xbox":
                p["output"]["xboxReportsSubmitted"] += delta
                p["output"]["reportsSubmittedTotal"] += delta
            elif mode == "ds4":
                p["output"]["ds4ReportsSubmitted"] += delta
                p["output"]["reportsSubmittedTotal"] += delta
            elif mode == "keyboard":
                p["keyboardReportsApplied"] += delta
    kb = tel["keyboard"]
    if 3 not in skip_in and 3 not in skip_out:
        kb["eventsSentTotal"] += 40
        kb["keyDownCount"] += 20
        kb["keyUpCount"] += 20


def init_monitor(tel):
    mon = ContinuousCorrectnessMonitor(stall_threshold_secs=9.5)
    modes = {p["slot"]: p["settings"]["outputMode"] for p in tel["players"]}
    devs = {p["slot"]: p["deviceId"] for p in tel["players"]}
    mon.set_baseline(0.0, tel, modes, devs)
    return mon


class TestContinuousCorrectnessMonitor(unittest.TestCase):
    def test_healthy_continuous_operation(self):
        tel = make_base_telemetry()
        mon = init_monitor(tel)
        for i in range(1, 11):
            advance_all(tel)
            v = mon.sample_window(i * 10.0, tel, sent_deltas={1: 600, 2: 600, 3: 600, 4: 600})
            self.assertEqual(v, [])
        s = mon.summary()
        self.assertEqual(s["sampling_windows_total"], 10)
        self.assertEqual(s["sampling_windows_passed"], 10)
        self.assertEqual(s["sampling_windows_failed"], 0)
        self.assertEqual(s["longest_unexpected_input_stall_secs"], 0.0)
        self.assertEqual(s["longest_unexpected_output_stall_secs"], 0.0)
        self.assertEqual(s["violations"], [])

    def test_frozen_accepted_input_detected(self):
        tel = make_base_telemetry()
        mon = init_monitor(tel)
        advance_all(tel, skip_in=(2,), skip_out=(2,))
        v = mon.sample_window(10.0, tel, sent_deltas={1: 600, 2: 600, 3: 600, 4: 600})
        self.assertTrue(any("P2: accepted input stalled" in msg for msg in v), v)

    def test_frozen_output_counters_detected_on_all_backends(self):
        for slot, label in [(1, "xbox"), (2, "ds4"), (3, "keyboard")]:
            with self.subTest(slot=slot, backend=label):
                tel = make_base_telemetry()
                mon = init_monitor(tel)
                advance_all(tel, skip_out=(slot,))
                v = mon.sample_window(10.0, tel, sent_deltas={1: 600, 2: 600, 3: 600, 4: 600})
                self.assertTrue(any(f"P{slot}: {label} backend output stalled" in msg for msg in v), v)

    def test_wrong_output_backend_and_keyboard_fallback_detected(self):
        # P2 DS4 silently switched to Xbox
        tel = make_base_telemetry()
        mon = init_monitor(tel)
        advance_all(tel)
        tel["players"][1]["output"]["activeKind"] = "xbox"
        v = mon.sample_window(10.0, tel)
        self.assertTrue(any("P2: incorrect active backend" in msg for msg in v), v)

        # P2 DS4 wrong product ID
        tel = make_base_telemetry()
        mon = init_monitor(tel)
        advance_all(tel)
        tel["players"][1]["output"]["ds4ProductId"] = 0x05C4
        v = mon.sample_window(10.0, tel)
        self.assertTrue(any("P2: wrong DS4 PID" in msg for msg in v), v)

        # P1 Xbox silent keyboard fallback
        tel = make_base_telemetry()
        mon = init_monitor(tel)
        advance_all(tel)
        tel["players"][0]["settings"]["outputMode"] = "keyboard"
        tel["players"][0]["keyboardReportsApplied"] += 5
        v = mon.sample_window(10.0, tel)
        self.assertTrue(any("P1: unexpected keyboard fallback" in msg for msg in v), v)

    def test_legitimate_counter_reset_passes_but_post_reset_freeze_fails(self):
        tel = make_base_telemetry()
        mon = init_monitor(tel)
        mon.notify_counter_reset(slot=1, t=10.0, grace_secs=12.0)
        advance_all(tel, skip_in=(1,), skip_out=(1,))
        p1 = tel["players"][0]
        p1["receivedPackets"] = 25
        p1["acceptedPackets"] = 25
        p1["output"]["xboxReportsSubmitted"] = 25
        p1["output"]["reportsSubmittedTotal"] = 25
        self.assertEqual(mon.sample_window(10.0, tel), [])
        self.assertGreaterEqual(mon.summary()["counter_resets_handled"], 1)

        # After grace expires, another window with zero progress after reset fails
        advance_all(tel, skip_in=(1,), skip_out=(1,))
        v = mon.sample_window(25.0, tel)
        self.assertTrue(any("P1: accepted input stalled" in msg for msg in v), v)

    def test_intentional_disconnect_and_ghost_detection(self):
        tel = make_base_telemetry()
        mon = init_monitor(tel)
        mon.begin_intentional_disconnect(1, t=10.0, grace_secs=5.0)
        advance_all(tel, skip_in=(1,), skip_out=(1,))
        p1 = tel["players"][0]
        p1["connected"] = False
        p1["connectionState"] = "disconnected"
        p1["output"]["activePlugged"] = False
        p1["output"]["activeKind"] = None
        # Window inside grace and after grace both pass cleanly
        self.assertEqual(mon.sample_window(11.0, tel), [])
        advance_all(tel, skip_in=(1,), skip_out=(1,))
        self.assertEqual(mon.sample_window(20.0, tel), [])

        # Ghost virtual controller left plugged fails after grace
        p1["output"]["activePlugged"] = True
        p1["output"]["activeKind"] = "xbox"
        advance_all(tel, skip_in=(1,), skip_out=(1,))
        v = mon.sample_window(30.0, tel)
        self.assertTrue(any("P1: ghost virtual controller" in msg for msg in v), v)

    def test_successful_reconnect_passes(self):
        tel = make_base_telemetry()
        mon = init_monitor(tel)
        mon.begin_intentional_disconnect(1, t=10.0, grace_secs=5.0)
        p1 = tel["players"][0]
        p1["connected"] = False
        p1["output"]["activePlugged"] = False
        p1["output"]["activeKind"] = None
        advance_all(tel, skip_in=(1,), skip_out=(1,))
        self.assertEqual(mon.sample_window(12.0, tel), [])

        mon.begin_reconnect(1, "aa01", t=13.0, grace_secs=5.0)
        p1["connected"] = True
        p1["output"]["activePlugged"] = True
        p1["output"]["activeKind"] = "xbox"
        p1["outputGen"] = 12
        p1["output"]["activeGeneration"] = 12
        advance_all(tel)
        self.assertEqual(mon.sample_window(20.0, tel), [])
        self.assertGreaterEqual(mon.summary()["generation_replacements_observed"], 1)

    def test_failed_reconnect_detected(self):
        tel = make_base_telemetry()
        mon = init_monitor(tel)
        mon.begin_intentional_disconnect(1, t=10.0, grace_secs=5.0)
        p1 = tel["players"][0]
        p1["connected"] = False
        p1["output"]["activePlugged"] = False
        p1["output"]["activeKind"] = None
        mon.begin_reconnect(1, "aa01", t=12.0, grace_secs=5.0)
        advance_all(tel, skip_in=(1,), skip_out=(1,))
        # Still inside grace -> allowed
        self.assertEqual(mon.sample_window(14.0, tel), [])
        # Past grace deadline -> failed reconnect violation
        advance_all(tel, skip_in=(1,), skip_out=(1,))
        v = mon.sample_window(20.0, tel)
        self.assertTrue(any("P1: failed reconnect" in msg for msg in v), v)

    def test_backend_generation_replacement_and_stale_generation(self):
        tel = make_base_telemetry()
        mon = init_monitor(tel)
        mon.begin_mode_transition(4, "ds4", t=10.0, grace_secs=5.0)
        p4 = tel["players"][3]
        p4["settings"]["outputMode"] = "ds4"
        p4["output"]["activeKind"] = "ds4"
        p4["output"]["ds4ProductId"] = DS4_PID_REV2
        p4["outputGen"] = 12
        p4["output"]["activeGeneration"] = 12
        advance_all(tel)
        self.assertEqual(mon.sample_window(20.0, tel), [])
        self.assertGreaterEqual(mon.summary()["generation_replacements_observed"], 1)

        # Stale activeGeneration behind outputGen outside grace must fail
        p4["outputGen"] = 14
        p4["output"]["activeGeneration"] = 12
        advance_all(tel)
        v = mon.sample_window(30.0, tel)
        self.assertTrue(any("P4: stale controller generation" in msg for msg in v), v)

    def test_mid_run_controller_freeze_caught_despite_large_cumulative_counters(self):
        tel = make_base_telemetry()
        mon = init_monitor(tel)
        # 6 healthy windows pushing counters well past 3,600
        for i in range(1, 7):
            advance_all(tel, delta=600)
            self.assertEqual(mon.sample_window(i * 10.0, tel), [])
        self.assertGreater(tel["players"][1]["output"]["ds4ReportsSubmitted"], 3600)

        # Window 7: P2 DS4 worker freezes mid-run while accepted input keeps flowing
        advance_all(tel, delta=600, skip_out=(2,))
        v = mon.sample_window(70.0, tel)
        self.assertTrue(any("P2: ds4 backend output stalled" in msg for msg in v), v)
        s = mon.summary()
        self.assertEqual(s["sampling_windows_passed"], 6)
        self.assertEqual(s["sampling_windows_failed"], 1)
        self.assertGreaterEqual(s["longest_unexpected_output_stall_secs"], 10.0)

    def test_unchanged_or_neutral_input_does_not_false_positive(self):
        tel = make_base_telemetry()
        mon = init_monitor(tel)
        # Accepted input increases with identical/neutral packets (changing_input=False)
        advance_all(tel, delta=300, skip_out=(1, 2, 3, 4))
        v = mon.sample_window(10.0, tel, changing_input=False)
        self.assertEqual(v, [])
        # Zero packets sent by clients -> no false input stall
        v2 = mon.sample_window(20.0, tel, sent_deltas={1: 0, 2: 0, 3: 0, 4: 0}, changing_input=False)
        self.assertEqual(v2, [])

    def test_queue_growth_overflow_unexpected_disconnect_and_stuck_keys(self):
        tel = make_base_telemetry()
        mon = init_monitor(tel)

        # Persistent queue growth (3 consecutive windows)
        tel["players"][0]["output"]["queueDepth"] = 3
        for i in range(1, 3):
            advance_all(tel)
            self.assertEqual(mon.sample_window(i * 10.0, tel), [])
        advance_all(tel)
        v_q = mon.sample_window(30.0, tel)
        self.assertTrue(any("P1: persistent queue growth" in msg for msg in v_q), v_q)

        # Overflow
        tel["players"][0]["output"]["queueDepth"] = 0
        tel["players"][0]["output"]["queueOverflowDrops"] += 2
        advance_all(tel)
        v_ov = mon.sample_window(40.0, tel)
        self.assertTrue(any("P1: queueOverflowDrops increased by 2" in msg for msg in v_ov), v_ov)

        # Stuck keyboard key held unchanged across 2 follow-up windows (streak 1 -> 2) with 0 key-up events
        held = [{"vk": 0x20, "extended": False, "scanOverride": 0}]
        tel["keyboard"]["osHeldKeys"] = copy.deepcopy(held)
        kb_up_frozen = tel["keyboard"]["keyUpCount"]
        advance_all(tel)
        tel["keyboard"]["keyUpCount"] = kb_up_frozen
        self.assertEqual(mon.sample_window(50.0, tel), [])
        advance_all(tel)
        tel["keyboard"]["keyUpCount"] = kb_up_frozen
        self.assertEqual(mon.sample_window(60.0, tel), [])
        advance_all(tel)
        tel["keyboard"]["keyUpCount"] = kb_up_frozen
        v_kb = mon.sample_window(70.0, tel)
        self.assertTrue(any("Keyboard keys stuck unchanged" in msg for msg in v_kb), v_kb)

        # Unexpected disconnect
        tel["players"][1]["connected"] = False
        tel["players"][1]["connectionState"] = "timeout"
        advance_all(tel)
        v_disc = mon.sample_window(80.0, tel)
        self.assertTrue(any("P2: unexpected disconnection" in msg for msg in v_disc), v_disc)

    def test_swap_keeps_port_modes_and_swaps_expected_device_ids(self):
        tel = make_base_telemetry()
        mon = init_monitor(tel)
        mon.begin_swap(1, 2, t=10.0, grace_secs=5.0)
        tel["players"][0]["deviceId"], tel["players"][1]["deviceId"] = "bb02", "aa01"
        tel["players"][0]["outputGen"] = tel["players"][0]["output"]["activeGeneration"] = 12
        tel["players"][1]["outputGen"] = tel["players"][1]["output"]["activeGeneration"] = 12
        advance_all(tel)
        # Verify post-grace healthy swap passes
        self.assertEqual(mon.sample_window(20.0, tel), [])


if __name__ == "__main__":
    unittest.main()
