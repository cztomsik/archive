# mnist-rs — Status

## Summary

A from-scratch MNIST digit classifier written in Rust. **No external
dependencies** — everything (PRNG, IDX parsing, MLP, Adam optimizer,
training loop, evaluation) is hand-rolled in a single `src/main.rs`.

**Result: 98.3% test accuracy** (0.0549 test loss) on the 10,000-sample
test set after 10 epochs, using the `circle` activation (each hidden unit
emits `(cos z, sin z)`) with cosine LR decay and a 128-unit hidden layer
(~103k params) — see **EXPERIMENTS.md**. The 256-wide circle version did
98.5%; the original tanh + fixed-lr baseline did 97.5% / 0.0789. ~400 it/s
(~5s/epoch) on this machine.

## How to run

```sh
# train + report loss/accuracy as it goes, final test loss + accuracy
cargo run --release
```

Data is expected in `data/` (see Data below). `data/` is gitignored.

## Model & config

| Item            | Value                                   |
|-----------------|-----------------------------------------|
| Architecture    | MLP `784 → 128 (ACT) → 10 (softmax)`, ~103k params; `ACT` pluggable, default `circle` (each unit emits `(cos z, sin z)` → 256 features) |
| Loss            | cross-entropy (mean per batch)          |
| Optimizer       | Adam, `lr = 1e-3` with cosine decay to 0, `β1 = 0.9`, `β2 = 0.999`, `eps = 1e-8` |
| Batch size      | 32                                      |
| Epochs          | 10                                      |
| Init            | Xavier-uniform (own SplitMix64 PRNG)    |
| Input scale     | pixels `/ 255 - 0.5` → `[-0.5, 0.5]`    |
| Matrices        | row-major flat `Vec<f32>`               |

Constants live at the top of `src/main.rs` (`IMG`, `HID`, `OUT`, `BATCH`,
`EPOCHS`, `LR`, ...).

## Training curve (latest run: circle + cosine decay, HID = 128)

```
epoch  1: loss 0.2575  acc 92.5%   (lr 9.76e-4)
epoch  2: loss 0.1195  acc 96.4%   (lr 9.05e-4)
epoch  3: loss 0.0874  acc 97.3%   (lr 7.94e-4)
epoch  4: loss 0.0644  acc 98.1%   (lr 6.55e-4)
epoch  5: loss 0.0464  acc 98.6%   (lr 5.00e-4)
epoch  6: loss 0.0325  acc 99.1%   (lr 3.45e-4)
epoch  7: loss 0.0210  acc 99.4%   (lr 2.06e-4)
epoch  8: loss 0.0137  acc 99.7%   (lr 9.5e-5)
epoch  9: loss 0.0100  acc 99.9%   (lr 2.4e-5)
epoch 10: loss 0.0085  acc 99.9%   (lr 0)

test (after training): loss 0.0549  acc 98.3%
```

Train (99.9%) vs test (98.3%) — ~1.5 pt gap, same as the 256-wide runs
(round-3 finding: halving the width did not shrink it).

## File layout

```
src/main.rs     # everything: Rng, IDX loaders, Mlp, adam_update, evaluate, main
data/           # raw IDX files (gitignored)
  train-images-idx3-ubyte
  train-labels-idx1-ubyte
  t10k-images-idx3-ubyte
  t10k-labels-idx1-ubyte
```

## Data

Standard MNIST IDX files, downloaded (gzipped) from
`storage.googleapis.com/cvdf-datasets/mnist` and gunzipped. The parser
tolerates the two header quirks found in the wild:
- 12-byte vs 16-byte image header (some mirrors pad it),
- label magic `0x00000001` (spec) vs `0x00000801` (what the real files ship).

## Notes / gotchas found during development

These were real bugs and are worth remembering:

1. **ReLU death** — with ReLU the hidden units all die (pre-activations
   drift negative, output collapses to a constant → ~11% acc, the most
   common digit). Switched to **tanh**, which cannot die.
2. **Label misalignment** — the training loop was reading images from the
   shuffled order but labels from the *unshuffled* array, so the net was
   trained on effectively random labels (loss stuck at ln 10 ≈ 2.30).
   Labels must follow the same shuffle: `y_train[order[row + i]]`.
3. **Cross-entropy sign** — it is `-ln p_y`, easy to write as subtracting
   the raw probability instead of its log.
4. **Backprop is verified correct** — a finite-difference gradcheck
   (f64 forward vs the f32 analytic gradient) agreed to ~1e-4 relative
   error before the training bug was found. That gradcheck scaffolding was
   removed to keep the file simple; re-adding it is a quick win if you
   change the math later.

## Experiments

- **Periodic activations** (2026-09-18): the hidden activation is pluggable
  via `const ACT` in `src/main.rs` (tanh / sin / tri / circle).
  Round 1 (fixed lr): tanh wins 97.5%. Round 2 (cosine decay): the standings
  flip — circle wins with
  98.5% (sin 98.4%, tri 98.3%, tanh 98.2%). Round 3 (HID 256→128): costs
  only 0.2–0.4 pt, halves wall-clock; **circle @ 128 = 98.3%** is now the
  default. Full write-up in **EXPERIMENTS.md**, logs in `runs/`.

## Possible next steps (not done)

- Persist weights (save/load) and a small CLI to classify one image
  (would justify an image-decoding dependency like `image`).
- Try `HID = 512`, or a second hidden layer.
- Add data augmentation or a small weight decay term.
