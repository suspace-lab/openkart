import os
from threading import Thread
import unittest

import numpy as np

from openkart_rl import ArenaClient, Env, KartWorker, _lib, describe

DATA = os.getenv("OPENKART_TEST_P3563_DATA")
CONFIG = dict(data=DATA, region="cn", track="village_R01", kart="dragonSaberX",
              character="bazzi")


class Contract(unittest.TestCase):
    def test_loaded_capabilities(self):
        caps = describe()
        self.assertEqual(caps["abi"], "okrl_v1")
        self.assertEqual(caps["driveSchema"], "openkart.drive/1")
        self.assertEqual(caps["tickMs"], 16)
        self.assertIs(caps["threadAffine"], True)
        self.assertEqual(caps["actionBits"], [
            "forward", "brake", "left", "right", "drift", "boost", "instantBoost", "swap",
        ])
        self.assertEqual(caps["era"]["default"], "auto")
        self.assertEqual(caps["era"]["autoBySpeed"]["standard"], "modern")
        self.assertTrue({"peak", "modern", "origin"} <= set(caps["era"]["enum"]))
        self.assertEqual(caps["rawWidths"], [48, 7])
        self.assertEqual(caps["policyWidths"], [40, 40, 6])
        with self.assertRaisesRegex(RuntimeError, "unknown variant"):
            Env("missing", "track", "kart", "driver", era="invalid")


@unittest.skipUnless(DATA, "requires local P3563 data")
class Pack(unittest.TestCase):
    def test_auto_and_explicit_eras(self):
        def trace(**kwargs):
            with Env(**CONFIG, preroll=200, repeat=8, **kwargs) as env:
                return np.stack([env.step([1])[0] for _ in range(20)])
        np.testing.assert_array_equal(trace(), trace(era="modern"))
        for era in ("peak", "origin"):
            self.assertTrue(np.isfinite(trace(era=era)).all())

    def test_branch_and_thread_ownership(self):
        with Env(**CONFIG, preroll=187, repeat=8) as env:
            _, status = env.reset()
            self.assertEqual(status[0, 1], 187)
            for _ in range(20):
                env.step([1])
            env.step([21])
            env.save()
            expected = env.step([21])
            env.reset()
            env.restore()
            for actual, want in zip(env.step([21]), expected):
                np.testing.assert_array_equal(actual.view("u4"), want.view("u4"))
            errors = []

            def foreign():
                try:
                    env.step([1])
                except RuntimeError as exc:
                    errors.append(str(exc))

            thread = Thread(target=foreign)
            thread.start()
            thread.join()
            self.assertEqual(errors, ["closed or foreign handle"])
            self.assertRaises(ValueError, env.step, np.ones(1, dtype=np.int32))
            self.assertRaises(IndexError, env.reset, -1)
        self.assertRaises(RuntimeError, env.last)

    def test_invalid_buffers_leave_state_and_storage_untouched(self):
        with Env(**CONFIG) as env:
            before = env.reset()
            out = np.full(55, -17, np.float32)
            for masks, count, dest, size in [
                (None, 1, out.ctypes.data, 55),
                (b"", 0, out.ctypes.data, 55),
                (b"1", 1, None, 55),
                (b"1", 1, out.ctypes.data + 1, 55),
                (b"1", 1, out.ctypes.data, 54),
            ]:
                self.assertEqual(_lib.okrl_v1_call(env._id, 1, 1, masks, count, dest, size), 0)
                self.assertEqual(_lib.okrl_v1_error(), b"invalid training buffer")
                np.testing.assert_array_equal(out, -17)
            for actual, want in zip(env.last(), before):
                np.testing.assert_array_equal(actual.view("u4"), want.view("u4"))

    def test_autoreset_and_final_observation(self):
        with Env(**CONFIG, count=3, threads=2, policy=True, limit=390, repeat=8) as env:
            start = env.reset()[0]
            for _ in range(15):
                env.step([1, 1, 1])
            env.reset(1)
            for _ in range(34):
                nxt, final, tail = env.step([1, 1, 1])
            np.testing.assert_array_equal(tail[:, 1], [2, 0, 2])
            np.testing.assert_array_equal(tail[:, 4], [49, 34, 49])
            np.testing.assert_array_equal(nxt[0], start[0])
            np.testing.assert_array_equal(nxt[1], final[1])
            self.assertGreater(final[0, 0], 0)
            self.assertGreater(nxt[1, 0], 0)

    def test_adapters(self):
        def decode(i):
            # Unique synthetic controls exercise byte translation and framing.
            return (i >> 2 & 3, i & 3, i >> 4 & 1, i >> 5 & 1, i >> 6)

        worker = KartWorker(decode, 3455.34, **CONFIG, limit=1)
        arena = ArenaClient(**CONFIG, limit=1)
        try:
            worker.send(b"R")
            np.testing.assert_array_equal(worker.read(40), arena.reset()[0])
            worker.send(b"S\x01")
            result = worker.read(86)
            obs, reward, done, info = arena.step([1])
            np.testing.assert_array_equal(result[:40], obs[0])
            self.assertEqual(reward[0], result[80])
            self.assertEqual(done[0], 1)
            self.assertTrue(info[0]["truncated"])
            self.assertRaises(ValueError, worker.send, b"S\x60")
            self.assertRaises(ValueError, arena.step, [128])
        finally:
            arena.close()
            worker.close()


if __name__ == "__main__":
    unittest.main()
