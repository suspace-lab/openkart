"""Fit a three-action steering policy from one demonstration and drive a fresh race."""
import argparse
import os
from pathlib import Path

import numpy as np
import torch

from openkart_rl import Env


def lateral(row):
    for i, distance in ((28, 25), (24, 10), (32, 50)):
        if row[i + 3]:
            return float(row[i]) * distance
    return 0.0


def drive(env, model=None):
    obs = env.reset()[0]
    examples = []
    for tick in range(1, 12001):
        x = lateral(obs[0])
        if model is None:
            label = 1 if x > 2 else 2 if x < -2 else 0
            examples.append((x, label))
        else:
            # Linear classifier, evaluated without calling the teacher.
            label = int(np.argmax(model[0] * x + model[1]))
        obs, _, tail = env.step([(1, 5, 9)[label]])
        if tail[0, 1]:
            print(f"{tick} ticks, progress {tail[0, 3]:.2f}, finish {tail[0, 5]:.0f} ms")
            if tail[0, 1] != 1:
                raise RuntimeError("episode truncated")
            return examples
    raise RuntimeError("missing episode boundary")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    torch.set_num_threads(1)
    torch.manual_seed(42)
    config = dict(data=os.environ["OPENKART_TEST_P3563_DATA"], region="cn",
                  track="village_R01", kart="dragonSaberX", character="bazzi", policy=True)
    with Env(**config) as env:
        xs, labels = zip(*drive(env))
    x = torch.tensor(xs, dtype=torch.float64)[:, None]
    y = torch.tensor(labels)
    actor = torch.nn.Linear(1, 3).double()
    optimizer = torch.optim.LBFGS(actor.parameters(), max_iter=100, line_search_fn="strong_wolfe")

    def closure():
        optimizer.zero_grad()
        loss = torch.nn.functional.cross_entropy(actor(x), y)
        loss.backward()
        return loss

    optimizer.step(closure)
    with args.output.open("xb") as file:
        np.savez(file, weight=actor.weight.detach().numpy().ravel(), bias=actor.bias.detach().numpy())
    with np.load(args.output, allow_pickle=False) as saved:
        model = saved["weight"], saved["bias"]
    with Env(**config) as env:
        drive(env, model)


if __name__ == "__main__":
    main()
