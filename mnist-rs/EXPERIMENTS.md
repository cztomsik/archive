# Experiment: periodic activation functions (2026-09-18)

**Question.** Can a *periodic* activation — one that just "rotates" the value
around, never stays still, and whose derivative never vanishes — beat the
tanh baseline and be immune to gradient problems?

**Setup.** Identical net and optimizer for every run: `784 -> 256 (ACT) -> 10`,
cross-entropy, Adam lr=1e-3, batch 32, 10 epochs, Xavier init, same seed. Only
the hidden activation changes (`const ACT` at the top of `src/main.rs`).
Circle doubles the readout width to 512 features (each unit emits a pair),
so its w2 is correspondingly larger — the only structural difference.

## Results

| Activation                | f(z)                    | f'(z)                    | test loss | test acc | final train acc |
|---------------------------|-------------------------|--------------------------|-----------|----------|-----------------|
| **tanh** (baseline)       | `tanh z`                | `1 - h^2`                | **0.0789**| **97.5%**| 98.5%           |
| tri                       | `(2/pi) asin(sin z)`    | `+/- 2/pi` (kink at peaks) | 0.1086  | 96.9%    | 97.9%           |
| circle                    | `(cos z, sin z)`        | `(-sin z, cos z)`, norm 1| 0.1174    | 96.9%    | 98.0%           |
| sin                       | `sin z`                 | `cos z` — zero at peaks  | 0.1195    | 96.4%    | 98.1%           |

Full logs in `runs/`.

## Round 2: cosine LR decay (2026-09-18)

Round 1 used a fixed lr = 1e-3, and the periodic runs were still creeping
down the loss when we stopped them — too hot to finish the job. Round 2
re-ran everything with **cosine decay**: lr falls from 1e-3
to 0 over the 18,750 steps (`cosine_lr` in `src/main.rs`).

| Activation                | test loss | test acc | final train acc | Δ vs round 1 |
|---------------------------|-----------|----------|-----------------|--------------|
| **circle**                | **0.0504**| **98.5%**| 100.0%          | **+1.6 pt**  |
| sin                       | 0.0518    | 98.4%    | 100.0%          | **+2.0 pt**  |
| tri                       | 0.0561    | 98.3%    | 99.9%           | +1.4 pt      |
| tanh (baseline)           | 0.0583    | 98.2%    | 99.6%           | +0.7 pt      |

Logs: `runs/cosine-*.log`.

### What changed

- **The standings flip.** Every activation gains ~1+ points, but the
  periodic ones gain the most: sin +2.0, circle +1.6, tri +1.4, tanh only
  +0.7. The periodic activations now occupy the top three, with **circle —
  the literal "rotation" — on top**. The user's original instinct was right:
  they were never losing on shape, they were losing on schedule.
- **The "never vanishes" ordering dies.** In round 1, tri (the strictest
  never-zero derivative) beat sin. Now it's the *worst* of the good three.
  Confirms the round-1 hypothesis the other way around: what tanh actually
  offers is zero-derivative **at saturation** as "stop pushing" feedback —
  and sin/circle's dead points at their peaks provide exactly that, for
  free. Bounded oscillation + saturation feedback is the useful property;
  "derivative never zero" is not.
- **circle > sin by 0.1 pt**: doubling the readout width (512 features)
  finally pays, but marginally.
- **Overfitting creeps in**: sin/circle hit 100% train acc; the
  train→test gap is ~1.4–1.5 pt for everyone (tanh 99.6→98.2, circle
  100→98.5). Comparable across the board; weight decay would be the next
  lever if it matters.

### Verdict (updated)

Yes — a periodic, "rotating" activation works, and with a proper descent
schedule it **beats** the tanh baseline: `circle` is the new champion at
**98.5% test acc / 0.0504 test loss** (up from 97.5% / 0.0789 for tanh on
fixed lr — and even tanh-with-decay at 98.2%). The derivative-never-vanishes
property is neither necessary nor sufficient for a good activation.

## Round 3: param cut — HID 256 → 128 (2026-09-18)

**Goal.** Not the best classifier — a better *recipe*: accuracy per
parameter and wall-clock speed. Halved the hidden width to 128 units
(~102k params for scalar activations, ~103k for circle — about half of
~203k). Same seed, cosine decay, 10 epochs. Logs: `runs/hid128-*.log`.

| Activation | acc @256 | **acc @128** | Δ   | test loss @128 | final train | train-test gap |
|------------|----------|--------------|-----|----------------|-------------|----------------|
| circle     | 98.5%    | **98.3%**    | -0.2| 0.0549         | 99.9%       | 1.6 pt         |
| sin        | 98.4%    | 98.1%        | -0.3| 0.0566         | 99.9%       | 1.8 pt         |
| tri        | 98.3%    | 97.9%        | -0.4| 0.0600         | 99.8%       | 1.9 pt         |
| tanh       | 98.2%    | 97.8%        | -0.4| 0.0704         | 99.2%       | 1.4 pt         |

### Findings

- **Halving the params costs 0.2–0.4 pt — essentially free.** Circle keeps
  98.3% at half the parameter count.
- **Standings unchanged**: circle > sin > tri ≳ tanh (tri's test loss
  0.0600 beats tanh's 0.0704 at 0.1 pt more accuracy).
- **Convergence by epochs: unchanged.** First epoch at train acc > 98%:
  circle e4/e4, sin e5/e5, tri e6/e5, tanh e6/e5 (@128/@256). Halving the
  width did not slow the descent — and each epoch is 2x faster
  (~4.7s vs ~9.8s, ~400 it/s vs ~190), so **wall-clock convergence is
  roughly doubled**.
- **The overfitting gap did NOT shrink** — it sits at ~1.5 pt for everyone
  at both widths. Width wasn't the overfitting driver here. The nuance:
  tanh@128 has the *smallest* gap (1.4 pt) only because it memorizes the
  least (99.2% train) *and* generalizes the worst (97.8%) — the periodic
  activations memorize more (99.9%) and still generalize better
  (98.1–98.3%). Gap size is not the whole story; the memorization is
  harmless interpolation, not variance damage.

### Verdict (updated)

The recipe for this project is now: **128 hidden units + `circle`
activation + Adam with cosine decay** → 98.3% test acc / 0.0549 test loss
on ~103k params, ~2x faster wall-clock than the 256-wide version. Both
`HID = 128` and `ACT = Circle` are the committed defaults. If squeezing
the remaining 1.5-pt gap becomes interesting, the levers are weight decay
or label smoothing — width was not the culprit.

## Round 4: the standard activations — ReLU family, ELU, GELU, swish (2026-10-08)

**Goal.** The periodic trio won rounds 2–3, but they're custom. Where do the
off-the-shelf activations stand on the now-committed recipe (128 units,
cosine decay, 10 epochs, same seed)? Added six more to the pluggable `Act`
set: classic ReLU, leaky ReLU, smooth leaky ReLU (a C¹ Leaky ReLU), ELU, GELU
(tanh approximation — std `f32::erf` is still unstable), and swish. Logs:
`runs/hid1-*.log`.

Sorted by test loss, with the round-3 periodic trio + tanh shown for reference:

| Activation          | f(z)                            | test loss | test acc | final train |
|---------------------|---------------------------------|-----------|----------|-------------|
| circle (ref)        | `(cos z, sin z)`                | 0.0549    | 98.3%    | 99.9%       |
| sin (ref)           | `sin z`                         | 0.0566    | 98.1%    | 99.9%       |
| tri (ref)           | `(2/pi) asin(sin z)`           | 0.0600    | 97.9%    | 99.8%       |
| **swish**           | `x * sigmoid(x)`                | **0.0637**| **98.1%**| 99.4%       |
| GELU                | `x * Phi(x)` (tanh approx)      | 0.0654    | 98.0%    | 99.4%       |
| ELU                 | `x` if x>0 else `e^x - 1`       | 0.0667    | 97.9%    | 99.2%       |
| smooth leaky ReLU   | C¹ Leaky ReLU (a=0.01, e=0.5)   | 0.0698    | 98.0%    | 99.2%       |
| tanh (baseline)     | `tanh z`                        | 0.0704    | 97.8%    | 99.2%       |
| leaky ReLU          | `x` if x>0 else `0.01 x`        | 0.0725    | 97.9%    | 99.0%       |
| ReLU                | `max(0, x)`                     | 0.0741    | 97.8%    | 98.9%       |

### Findings

- **swish is the best of the standard family** — 98.1% acc (tied with sin,
  second only to circle) *and* the lowest non-periodic test loss (0.0637).
  It's the single best off-the-shelf activation in the table, within ~0.2 pt
  acc / 0.9% loss of the circle champion.
- **Standard-activation order:** swish > GELU > ELU > smooth-leaky > tanh >
  leaky > ReLU. The smooth, non-saturating-below-zero ones (swish/GELU/ELU)
  all beat the saturating tanh on loss; the sharper ReLU variants (ReLU,
  leaky) sit at the bottom — the round-1 "ReLU's *slope* is the problem"
  finding, now on the committed recipe.
- **Smoothing the kink helps a little.** smooth leaky ReLU (C¹, 0.0698) beats
  plain leaky ReLU (kink, 0.0725) by 0.1 pt acc and ~0.3% loss — the
  quadratic bridge around the dead half-space is worth something.
- **The dead-ReLU story, quantified.** ReLU has the worst loss (0.0741) and
  the lowest train fit (98.9%) of the set — the zero-slope `z <= 0` half-space
  drops units out. Leaky ReLU's tiny slope rescues most of that
  (98.9% → 99.0% train, +0.1 acc), but the 0.01 slope barely restores the
  negative region's contribution.
- **The periodic trio still owns the top on loss.** circle/sin/tri hold
  0.0549–0.0600; no standard activation cracks 0.0637. swish comes closest.

### Verdict (updated)

`circle` remains the overall champion (0.0549 / 98.3%). If you'd rather use a
vanilla, well-known activation, **swish** is the pick: 0.0637 / 98.1%, the
best of the standard family and comfortably ahead of the tanh baseline. GELU
is a close second (0.0654 / 98.0%).

## The math up front

- What protects against vanishing gradients is the **derivative**, not the
  value. (ReLU's *value* is zero on half the real line and that's fine; its
  *slope* is the problem.)
- Any activation that is **bounded + differentiable + periodic** must have a
  zero derivative somewhere: it attains its max/min, and there f' = 0
  (extreme value theorem). So "periodic and never-zero-gradient" is
  impossible while staying bounded and smooth. The candidates split as:
  - **tri** — never zero except at the kinks (not differentiable there).
  - **sin** — the theorem's sacrificial lamb: derivative zero at every peak.
  - **circle** — a literal rotation onto the unit circle; the Jacobian never
    vanishes *as a map* (though any one sample's dz can be zero for a
    specific upstream direction).

## What happened

**tanh still wins.** 97.5% vs 96.4–96.9% for all the periodic candidates.
Its derivative `1 - h^2` *does* shrink as units saturate — and that turns out
to be a feature, not a bug: it tells the network "this unit is at its limit,
stop pushing it." A derivative that can never vanish removes that saturation
feedback, so the net keeps grinding against its own ceilings and settles at a
lower train accuracy (97.9–98.1% vs 98.5%).

**The "no vanishing gradient" property was solving a problem tanh didn't
have.** The original ReLU-death bug was about a whole half-space with zero
slope that the net drifted into and got stuck in. Tanh's zero-slope set is a
thin neighborhood of `|h| -> 1` that training learns to avoid. Removing it
bought at most ~0.5 points and cost ~0.6 overall.

**tri > sin (+0.5 pt)** matches the theorem: sin's dead points at the peaks
cost something; tri's constant non-zero slope (except kinks) recovers most of
it. Consistent, small, as predicted.

**circle = tri** despite 2x the readout width (512 features). The extra
redundancy (a cos and sin per unit) buys no accuracy; the readout is just
summing rotating vectors.

**Convergence style differs, though.** All the periodic candidates learn the
easy part *faster* than tanh (epoch 2: sin 96.4% / circle 96.5% / tri 96.0%
vs tanh 95.4%) and then plateau early. Tanh is slower off the line but keeps
improving through epoch 10. The sum of `sin(w.x + b)` terms is a
Fourier-like expansion over linear features, which is surprisingly good at
drawing the coarse digit shapes and worse at the fine margin.

## Verdict

Periodic activations are a fun, mostly-viable family — sin/tri/circle all
clear 96% — but the "never vanishes" property is not the property a good
activation needs. What tanh actually offers: non-zero gradient in the
operating range, *bounded* values and gradients, and vanishing gradient at
the saturation boundary as regulatory feedback. If we keep chasing this
thread, the most promising "never-vanishing" design without poles is a
monotone lift like `tanh(z) + c*z` (derivative `sech^2(z) + c >= c > 0`,
still bounded-derivative and well-conditioned) — or frequency-scaled variants
`sin(w z)`, `tri(w z)` with `w > 1` for finer harmonics.

## How to re-run

```sh
# flip the const at the top of src/main.rs, then:
const ACT: Act = Act::Sin;
cargo run --release 2>&1 | tee runs/sin.log
```
