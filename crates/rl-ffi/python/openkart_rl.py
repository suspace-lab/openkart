"""Local OpenKart NumPy bindings. Build with cargo build --release -p openkart-rl-ffi."""
import ctypes as c
import json
import os
from pathlib import Path
import sys

import numpy as np


def _load():
    name = {"darwin": "libopenkart_rl_ffi.dylib", "win32": "openkart_rl_ffi.dll"}.get(
        sys.platform, "libopenkart_rl_ffi.so"
    )
    default = Path(__file__).resolve().parents[3] / "target" / "release" / name
    lib = c.CDLL(os.environ.get("OPENKART_RL_LIB", default))
    handle, size, uint = c.c_uint64, c.c_size_t, c.c_uint32
    lib.okrl_v1_describe.argtypes = []
    lib.okrl_v1_describe.restype = c.c_char_p
    lib.okrl_v1_error.argtypes = []
    lib.okrl_v1_error.restype = c.c_char_p
    lib.okrl_v1_create.argtypes = [c.c_char_p]
    lib.okrl_v1_create.restype = handle
    lib.okrl_v1_call.argtypes = [handle, uint, uint, c.c_char_p, size, c.c_void_p, size]
    lib.okrl_v1_call.restype = c.c_int32
    lib.okrl_v1_drop.argtypes = [handle]
    lib.okrl_v1_drop.restype = c.c_int32
    return lib


_lib = _load()


def _check(value):
    if not value:
        raise RuntimeError(_lib.okrl_v1_error().decode())
    return value


def describe():
    """Report the loaded library's rules, action bits, layouts and snapshot support."""
    return json.loads(_check(_lib.okrl_v1_describe()))


class Env:
    """Exclusive, thread-affine batch. Each returned array owns or retains its storage."""

    def __init__(self, data, track, kart, character, *, count=1, threads=1,
                 limit=12000, preroll=0, region="auto", laps=1, speed="standard",
                 era="auto", mode="time-attack", policy=False, repeat=1):
        if not isinstance(repeat, int) or not 1 <= repeat <= 0xffffffff:
            raise ValueError("repeat must be a positive uint32")
        config = dict(data=os.fspath(data), track=track, kart=kart, character=character,
                      count=count, threads=threads, limit=limit, preroll=preroll,
                      region=region, laps=laps, speed=speed, era=era, mode=mode, policy=policy)
        self.n, self.policy, self.repeat = count, policy, repeat
        self.obs_dim = 40 if policy else 48
        self._size = count * (86 if policy else 55)
        self._id = _check(_lib.okrl_v1_create(json.dumps(config).encode()))

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.close()

    def close(self):
        if self._id:
            _check(_lib.okrl_v1_drop(self._id))
            self._id = 0

    def _call(self, op, arg=0, actions=b""):
        out = np.empty(self._size, np.float32)
        _check(_lib.okrl_v1_call(self._id, op, arg, actions, len(actions),
                                 out.ctypes.data, self._size))
        return out

    def _split(self, out):
        if self.policy:
            k = self.n * 40
            return (out[:k].reshape(self.n, 40), out[k:2*k].reshape(self.n, 40),
                    out[2*k:].reshape(self.n, 6))
        rows = out.reshape(self.n, 55)
        return rows[:, :48], rows[:, 48:]

    def reset(self, row=None):
        """Return the entire batch. Optionally restart only one row."""
        if row is None:
            return self._split(self._call(0))
        if not isinstance(row, int) or not 0 <= row < self.n:
            raise IndexError("invalid row")
        return self._split(self._call(2, row))

    def last(self):
        return self._split(self._call(5))

    def save(self):
        """Replace the single in-memory checkpoint on a static one-row session."""
        self._call(3)

    def restore(self):
        return self._split(self._call(4))

    def step(self, masks):
        return self._split(self._call(1, self.repeat, _bytes(masks, self.n)))


def _bytes(masks, count):
    if isinstance(masks, np.ndarray):
        if masks.dtype != np.uint8 or masks.shape != (count,):
            raise ValueError("expected uint8[count]")
        return masks.tobytes()
    if isinstance(masks, (int, np.integer)) or len(masks) != count:
        raise ValueError("expected one mask per row")
    return bytes(masks)


class KartWorker:
    """Local worker for kart-train's VecEnv. Pass action_space.decode_action."""

    engines_used = {"openkart"}
    obs_dim = 40

    def __init__(self, decode_action, lap_length, **config):
        table = []
        for i in range(96):
            steer, acc, drift, boost, instant = decode_action(i)
            table.append(acc | steer << 2 | drift << 4 | boost << 5 | instant << 6)
        if len(set(table)) != 96 or not all(0 <= m < 128 for m in table):
            raise ValueError("unsupported action encoding")
        self.table = bytes(table) + bytes(160)
        self.env = Env(policy=True, **config)
        self.n, self.lap_length = self.env.n, lap_length
        self._result = None

    def send(self, request):
        if request == b"R":
            self._result = self.env._call(0)[:self.n * 40]
        elif request[:1] == b"S" and len(request) == self.n + 1 and max(request[1:]) < 96:
            masks = request[1:].translate(self.table)
            self._result = self.env._call(1, self.env.repeat, masks)
        else:
            raise ValueError("invalid worker request")

    def read(self, count):
        if self._result is None or count != self._result.size:
            raise ValueError("unexpected response length")
        result, self._result = self._result, None
        return result

    def close(self):
        self.env.close()


class ArenaClient:
    """Starter Kit 03 local training interface, one 16 ms decision per tick."""

    obs_dim = 40

    def __init__(self, **config):
        self.env = Env(policy=True, repeat=1, **config)
        self.num_envs = self.env.n

    def reset(self):
        return self.env.reset()[0]

    def step(self, masks):
        actions = _bytes(masks, self.num_envs)
        if max(actions) >= 128:
            raise ValueError("Arena uses seven bits")
        obs, final, tail = self.env.step(actions)
        info = [dict(speedKmh=float(row[0] * 300), distance=float(t[3]),
                     finished=bool(t[1] == 1), truncated=bool(t[1] == 2),
                     finish_ms=float(t[5])) for row, t in zip(final, tail)]
        return obs, tail[:, 0], (tail[:, 1] != 0).astype(np.float32), info

    def close(self):
        self.env.close()
