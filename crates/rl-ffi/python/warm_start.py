"""Train and replay a local steering policy with a trainer's own network.

Put the directory containing train.py or train_ppo.py on PYTHONPATH. Saves a
PyTorch state dict for initialization, without optimizer or trainer state.
"""
import argparse
import os
from pathlib import Path

import numpy as np
import torch
from torch.nn import functional as F

from openkart_rl import ArenaClient, Env, KartWorker


def demonstrations(race, seed):
    rng = np.random.default_rng(seed)
    samples, labels = [], []
    with Env(**race, count=4, threads=4, policy=True) as env:
        obs = env.reset()[0]
        for _ in range(6500):
            offset = np.where(obs[:, 31], obs[:, 28] * 25,
                              np.where(obs[:, 27], obs[:, 24] * 10, obs[:, 32] * 50))
            steer = np.where(offset > 2, 1, np.where(offset < -2, 2, 0))
            samples.append(obs)
            labels.append(steer)
            actions = np.array([1, 5, 9], dtype=np.uint8)[steer]
            # Keep the teacher label for recovery states after a steering error.
            for row, probability in enumerate((0, .01, .04, .08)):
                if rng.random() < probability:
                    actions[row] = rng.choice([1, 5, 9])
            obs, _, _ = env.step(actions)
    return torch.from_numpy(np.concatenate(samples)), torch.from_numpy(np.concatenate(labels))


def fit(actor, race, arena, seed):
    x, y = demonstrations(race, seed)
    optimizer = torch.optim.Adam(actor.parameters(), lr=.004)
    # Keep the full input shape. Restrict imitation to three lateral offsets
    # so that the policy cannot learn the lap from time or section number.
    mask = torch.zeros(40)
    mask[[24, 28, 32]] = 1.
    x = x * mask
    with torch.no_grad():
        (actor.trunk if arena else actor.actor)[0].weight.mul_(mask)
    for _ in range(850):
        ix = torch.randint(len(x), (256,))
        inputs, steer = x[ix], y[ix]
        if arena:
            logits, _ = actor.forward_actor(inputs)
            target = torch.zeros_like(logits)
            target[:, 0] = 1
            target[:, 2] = (steer == 1).float()
            target[:, 3] = (steer == 2).float()
            loss = F.binary_cross_entropy_with_logits(logits, target)
        else:
            logits = actor.actor(actor.norm(inputs)).split(actor.heads, dim=-1)
            targets = [steer, torch.ones_like(steer)] + [torch.zeros_like(steer)] * 3
            loss = sum(F.cross_entropy(head, target) for head, target in zip(logits, targets))
        optimizer.zero_grad()
        loss.backward()
        optimizer.step()
    print(f"{len(x)} samples, last minibatch loss {loss.item():.6f}")


@torch.no_grad()
def evaluate(actor, race, arena):
    if arena:
        from train_ppo import bits_to_masks

        env = ArenaClient(**race)
        try:
            obs = env.reset()
            for _ in range(12000):
                logits, _ = actor.forward_actor(torch.from_numpy(obs))
                obs, _, done, info = env.step(bits_to_masks((logits > 0).numpy()))
                if done[0]:
                    print(info[0])
                    return info[0]["finished"]
            return False
        finally:
            env.close()

    import train
    from action_space import decode_action

    # drive_race reads progress from the terminal row. It does not need the
    # optional lap length used for the upstream trainer's startup message.
    env = train.VecEnv([KartWorker(decode_action, None, **race)])
    try:
        result = train.drive_race(actor, env, "cpu", True, 1)
        print(result)
        return result[0] == "finished"
    finally:
        env.close()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("trainer", choices=["kart-train", "arena"])
    parser.add_argument("weights", type=Path)
    parser.add_argument("--evaluate-only", action="store_true",
                        help="load an existing state dict and skip fitting")
    parser.add_argument("--eval-track", action="append",
                        help="track to evaluate, repeat for more tracks (default village_R01)")
    args = parser.parse_args()
    arena = args.trainer == "arena"
    if arena:
        from train_ppo import ActorCriticPolicy as Policy
    else:
        from train import Policy

    torch.set_num_threads(1)
    torch.manual_seed(42)
    race = dict(data=os.environ["OPENKART_TEST_P3563_DATA"], region="cn",
                track="village_R01", kart="dragonSaberX", character="bazzi")
    if not args.evaluate_only:
        actor = Policy(40)
        fit(actor, race, arena, 42)
        with args.weights.open("xb") as file:
            torch.save(actor.state_dict(), file)
    restored = Policy(40)
    restored.load_state_dict(torch.load(args.weights, map_location="cpu", weights_only=True))
    tracks = args.eval_track or [race["track"]]
    finished = 0
    for track in tracks:
        print(track)
        finished += int(evaluate(restored.eval(), dict(race, track=track), arena))
    print(f"finished {finished}/{len(tracks)}")
    if finished != len(tracks):
        raise SystemExit("one or more episodes truncated")


if __name__ == "__main__":
    main()
