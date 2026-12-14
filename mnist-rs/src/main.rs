//! MNIST classifier from scratch: MLP 784 -> 128 (ACT) -> 10 (softmax),
//! trained with Adam. Zero dependencies — IDX files are parsed by hand.
//!
//! The hidden activation `ACT` is pluggable (see `Act` below) — flip the
//! `ACT` const to run an experiment. Everything else is identical.
//!
//! Run: cargo run --release

use std::fs::File;
use std::io::Read;
use std::time::Instant;

const IMG: usize = 784; // 28 x 28 pixels, flattened
const HID: usize = 128; // hidden units (was 256 — round-3 param-cut experiment)
const OUT: usize = 10;
const BATCH: usize = 32;
const EPOCHS: u32 = 10;
const LR: f32 = 1e-3;
const BETA1: f32 = 0.9;
const BETA2: f32 = 0.999;
const EPS: f32 = 1e-8;

const TRAIN_IMG: &str = "data/train-images-idx3-ubyte";
const TRAIN_LBL: &str = "data/train-labels-idx1-ubyte";
const TEST_IMG: &str = "data/t10k-images-idx3-ubyte";
const TEST_LBL: &str = "data/t10k-labels-idx1-ubyte";

// ---------------------------------------------------------------------------
// Pluggable hidden-layer activation. The experiment under test: can a
// *periodic* activation whose derivative never vanishes beat tanh?
//
//   Tanh    baseline. Derivative 1 - h^2 shrinks as |h| -> 1, but the net
//           has a huge operating range so it rarely actually dies.
//   Sin     derivative cos — zero at every peak. This is forced on any
//           bounded, differentiable, periodic function (extreme value
//           theorem), so sin is the theorem's sacrificial lamb.
//   Tri     triangle wave (2/pi) * asin(sin z). Slope +/-2/pi, never zero
//           except at the kinks (not differentiable exactly there).
//   Circle  a literal rotation: each unit emits (cos z, sin z) — doubles
//           the feature width. The Jacobian (-sin z, cos z) has norm 1
//           and never vanishes as a map.
//   SmoothLReLU  continuously-differentiable Leaky ReLU (a=0.01, e=0.5):
//           a small linear slope for z <= -e, a quadratic bridge on
//           (-e, 0), and identity for z >= 0.
//   ReLU      classic max(0, z). Derivative 1 for z > 0, 0 for z <= 0 —
//           the "dead ReLU" kink: the whole z <= 0 half-space has zero
//           slope and can permanently kill a unit.
//   LeakyReLU ReLU with a small non-zero slope (a=0.01) on z < 0 so units
//           can never fully die: f(z) = z if z >= 0 else a*z.
//   ELU       Exponential Linear Unit (a=1.0): f(z) = z if z > 0 else
//           a*(e^z - 1). Smooth, non-saturating below zero, output drifts
//           toward -a (non-zero mean) unlike ReLU/leaky.
//   GELU      Gaussian Error Linear Unit: f(z) = z * Phi(z), where Phi is
//           the standard-normal CDF. Uses the tanh approximation
//           0.5 z (1 + tanh(a (z + b z^3))), max error < 1e-3.
//   Swish     f(x) = x * sigmoid(x) = x / (1 + e^-x). Smooth, roughly
//           identity for x > 0, dips to a small negative min near x ~ -1.3.
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
#[allow(dead_code)] // variants not selected by ACT below are compiled out
enum Act {
    Tanh,
    Sin,
    Tri,
    Circle,
    SmoothLReLU,
    ReLU,
    LeakyReLU,
    ELU,
    GELU,
    Swish,
}

// Default is the current champion (see EXPERIMENTS.md, rounds 2-3).
const ACT: Act = Act::Circle; // <- flip this to run an experiment

// SmoothLReLU parameters (see the piecewise definition in `apply`/`back`).
const SLR_ALPHA: f32 = 0.01;
const SLR_EPS: f32 = 0.5;

// LeakyReLU negative-side slope.
const LK_ALPHA: f32 = 0.01;

// ELU negative-side coefficient (the classic value).
const ELU_ALPHA: f32 = 1.0;

impl Act {
    /// Outputs per hidden unit (Circle emits a pair).
    const fn fanout(self) -> usize {
        match self {
            Act::Circle => 2,
            _ => 1,
        }
    }

    /// Post-activation value(s) for pre-activation `z` (writes `fanout`).
    fn apply(self, z: f32, out: &mut [f32]) {
        match self {
            Act::Tanh => out[0] = z.tanh(),
            Act::Sin => out[0] = z.sin(),
            Act::Tri => out[0] = 2.0 / std::f32::consts::PI * z.sin().asin(),
            Act::Circle => {
                out[0] = z.cos();
                out[1] = z.sin();
            }
            Act::SmoothLReLU => {
                let a = SLR_ALPHA;
                let e = SLR_EPS;
                out[0] = if z <= -e {
                    a * z + e * (a - 1.0) / 2.0
                } else if z < 0.0 {
                    (1.0 - a) * z * z / (2.0 * e) + z
                } else {
                    z
                };
            }
            Act::ReLU => out[0] = z.max(0.0),
            Act::LeakyReLU => out[0] = if z >= 0.0 { z } else { LK_ALPHA * z },
            Act::ELU => out[0] = if z > 0.0 { z } else { ELU_ALPHA * (z.exp() - 1.0) },
            Act::GELU => {
                // tanh approximation: 0.5 z (1 + tanh(a (z + b z^3)))
                let a = std::f32::consts::SQRT_2 / std::f32::consts::PI.sqrt();
                let b = 0.044715;
                let t = (a * (z + b * z * z * z)).tanh();
                out[0] = 0.5 * z * (1.0 + t);
            }
            Act::Swish => {
                let s = 1.0 / (1.0 + (-z).exp()); // sigmoid(z)
                out[0] = z * s;
            }
        }
    }

    /// dL/dz for one unit: `dh` is the upstream gradient over its `fanout`
    /// outputs, `z` the pre-activation, `h` the post-activation values.
    fn back(self, z: f32, h: &[f32], dh: &[f32]) -> f32 {
        match self {
            Act::Tanh => dh[0] * (1.0 - h[0] * h[0]),
            Act::Sin => dh[0] * z.cos(),
            Act::Tri => {
                let slope = if z.cos() >= 0.0 { 1.0 } else { -1.0 };
                dh[0] * 2.0 / std::f32::consts::PI * slope
            }
            Act::Circle => dh[0] * -h[1] + dh[1] * h[0], // (-sin z, cos z) . dh
            Act::SmoothLReLU => {
                // d f/d z is continuous: a for z <= -e, 1 + (1-a) z / e in
                // (-e, 0), and 1 for z >= 0 (matches `a` at -e and 1 at 0).
                let a = SLR_ALPHA;
                let e = SLR_EPS;
                let d = if z <= -e {
                    a
                } else if z < 0.0 {
                    1.0 + (1.0 - a) * z / e
                } else {
                    1.0
                };
                dh[0] * d
            }
            // 0 on the whole z <= 0 half-space (the dead-ReLU kink).
            Act::ReLU => dh[0] * f32::from(z > 0.0),
            Act::LeakyReLU => dh[0] * if z >= 0.0 { 1.0 } else { LK_ALPHA },
            // d/dz [a(e^z - 1)] = a e^z = f(z) + a, using the stored value.
            Act::ELU => dh[0] * if z > 0.0 { 1.0 } else { h[0] + ELU_ALPHA },
            // d/dz of the tanh form: 0.5(1+t) + 0.5 z (1 - t^2) a (1 + 3 b z^2).
            Act::GELU => {
                let a = std::f32::consts::SQRT_2 / std::f32::consts::PI.sqrt();
                let b = 0.044715;
                let t = (a * (z + b * z * z * z)).tanh();
                let d = 0.5 * (1.0 + t) + 0.5 * z * (1.0 - t * t) * a * (1.0 + 3.0 * b * z * z);
                dh[0] * d
            }
            // d/dz [x sigmoid(x)] = sigmoid(x) + x * sigmoid(x) * (1 - sigmoid(x)).
            Act::Swish => {
                let s = 1.0 / (1.0 + (-z).exp());
                dh[0] * (s + z * s * (1.0 - s))
            }
        }
    }

    fn name(self) -> &'static str {
        match self {
            Act::Tanh => "tanh",
            Act::Sin => "sin",
            Act::Tri => "tri",
            Act::Circle => "circle (cos, sin)",
            Act::SmoothLReLU => "smooth leaky ReLU",
            Act::ReLU => "ReLU",
            Act::LeakyReLU => "leaky ReLU",
            Act::ELU => "ELU",
            Act::GELU => "GELU",
            Act::Swish => "swish",
        }
    }
}

/// Total feature width leaving the hidden layer for the active activation.
const HIDF: usize = HID * ACT.fanout();

// ---------------------------------------------------------------------------
// Tiny PRNG (SplitMix64) — for weight init and shuffling, no `rand` crate.
// ---------------------------------------------------------------------------

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Rng(seed)
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in [0, 1).
    fn next_f32(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / 16_777_216.0
    }

    /// Uniform in [lo, hi).
    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.next_f32()
    }

    /// Fisher-Yates shuffle.
    fn shuffle(&mut self, v: &mut [usize]) {
        for i in (1..v.len()).rev() {
            let j = (self.next_u64() % (i as u64 + 1)) as usize;
            v.swap(i, j);
        }
    }
}

// ---------------------------------------------------------------------------
// IDX loading (big-endian headers, then raw data).
// ---------------------------------------------------------------------------

fn be32(buf: &[u8], off: usize) -> u32 {
    u32::from_be_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

fn be16(buf: &[u8], off: usize) -> u16 {
    u16::from_be_bytes([buf[off], buf[off + 1]])
}

/// Reads an IDX-3 image file, returns a flat u8 pixel buffer (n * 784 bytes).
fn load_images(path: &str) -> Vec<u8> {
    let mut buf = Vec::new();
    File::open(path)
        .unwrap_or_else(|e| panic!("cannot open {path}: {e}"))
        .read_to_end(&mut buf)
        .expect("read images");
    assert_eq!(be32(&buf, 0), 0x0000_0803, "bad image magic in {path}");
    let n = be32(&buf, 4) as usize;
    // Most mirrors use a 12-byte header; some (e.g. cvdf-datasets) pad it to 16.
    let hdr = if buf.len() == 12 + n * IMG {
        12
    } else if buf.len() == 16 + n * IMG {
        16
    } else {
        panic!("size mismatch in {path}: {} bytes for {n} images", buf.len())
    };
    // rows/cols sit right before the pixel data, with 2 pad bytes in the 16-byte variant
    let (rows, cols) = if hdr == 12 {
        (be16(&buf, 8), be16(&buf, 10))
    } else {
        (be16(&buf, 10), be16(&buf, 14))
    };
    assert_eq!((rows, cols), (28, 28), "unexpected dims in {path}");
    buf.split_off(hdr)
}

/// Reads an IDX-1 label file.
fn load_labels(path: &str) -> Vec<u8> {
    let mut buf = Vec::new();
    File::open(path)
        .unwrap_or_else(|e| panic!("cannot open {path}: {e}"))
        .read_to_end(&mut buf)
        .expect("read labels");
    // The spec says 0x00000001, but the canonical files (and most mirrors)
    // actually ship with 0x00000801 — accept both.
    let magic = be32(&buf, 0);
    assert!(magic == 0x0000_0001 || magic == 0x0000_0801, "bad label magic in {path}: {magic:#x}");
    let n = be32(&buf, 4) as usize;
    assert_eq!(buf.len(), 8 + n, "size mismatch in {path}");
    buf.split_off(8)
}

// ---------------------------------------------------------------------------
// A dense layer: y = x @ w^T + b. `w` is [out_dim x in_dim] row-major,
// `b` is [out_dim]. The Adam moment buffers travel with the layer, so a
// training step is a single `adam_update` per layer.
// ---------------------------------------------------------------------------

struct Linear {
    in_dim: usize,
    out_dim: usize,
    w: Vec<f32>,
    b: Vec<f32>,
    // Adam first/second moments, one buffer per parameter
    m_w: Vec<f32>,
    v_w: Vec<f32>,
    m_b: Vec<f32>,
    v_b: Vec<f32>,
}

impl Linear {
    /// Xavier-uniform init, drawing `out_dim * in_dim` values from `rng`.
    fn new(rng: &mut Rng, in_dim: usize, out_dim: usize) -> Self {
        let l = (6.0 / (in_dim + out_dim) as f32).sqrt();
        Self {
            in_dim,
            out_dim,
            w: (0..in_dim * out_dim).map(|_| rng.range(-l, l)).collect(),
            b: vec![0.0; out_dim],
            m_w: vec![0.0; in_dim * out_dim],
            v_w: vec![0.0; in_dim * out_dim],
            m_b: vec![0.0; out_dim],
            v_b: vec![0.0; out_dim],
        }
    }

    /// Forward for a batch of `b` samples: x [b x in_dim] -> out [b x out_dim].
    fn forward(&self, b: usize, x: &[f32], out: &mut [f32]) {
        for i in 0..b {
            let xrow = &x[i * self.in_dim..(i + 1) * self.in_dim];
            for o in 0..self.out_dim {
                let mut s = self.b[o];
                for k in 0..self.in_dim {
                    s += self.w[o * self.in_dim + k] * xrow[k];
                }
                out[i * self.out_dim + o] = s;
            }
        }
    }

    /// Backprop for one sample. `x` [in_dim] is the input, `dy` [out_dim] the
    /// upstream gradient at the output. Accumulates weight/bias gradients into
    /// `g_w`/`g_b`; if `dx` is provided, also accumulates the input gradient
    /// there (the caller zeroes it first).
    fn backward_sample(
        &self,
        x: &[f32],
        dy: &[f32],
        g_w: &mut [f32],
        g_b: &mut [f32],
        dx: Option<&mut [f32]>,
    ) {
        match dx {
            Some(dx) => {
                for o in 0..self.out_dim {
                    let d = dy[o];
                    g_b[o] += d;
                    for i in 0..self.in_dim {
                        g_w[o * self.in_dim + i] += d * x[i];
                        dx[i] += self.w[o * self.in_dim + i] * d;
                    }
                }
            }
            None => {
                for o in 0..self.out_dim {
                    let d = dy[o];
                    g_b[o] += d;
                    for i in 0..self.in_dim {
                        g_w[o * self.in_dim + i] += d * x[i];
                    }
                }
            }
        }
    }

    /// One Adam step for this layer's parameters at global step `t`.
    fn adam_update(&mut self, t: u32, lr: f32, g_w: &[f32], g_b: &[f32]) {
        let b1c = 1.0 - BETA1.powi(t as i32);
        let b2c = 1.0 - BETA2.powi(t as i32);
        for ((pw, gw), (mw, vw)) in self
            .w
            .iter_mut()
            .zip(g_w.iter())
            .zip(self.m_w.iter_mut().zip(self.v_w.iter_mut()))
        {
            *mw = BETA1 * *mw + (1.0 - BETA1) * gw;
            *vw = BETA2 * *vw + (1.0 - BETA2) * gw * gw;
            *pw -= lr * (*mw / b1c) / ((*vw / b2c).sqrt() + EPS);
        }
        for ((pb, gb), (mb, vb)) in self
            .b
            .iter_mut()
            .zip(g_b.iter())
            .zip(self.m_b.iter_mut().zip(self.v_b.iter_mut()))
        {
            *mb = BETA1 * *mb + (1.0 - BETA1) * gb;
            *vb = BETA2 * *vb + (1.0 - BETA2) * gb * gb;
            *pb -= lr * (*mb / b1c) / ((*vb / b2c).sqrt() + EPS);
        }
    }
}

// ---------------------------------------------------------------------------
// The model: a linear projection into the hidden space, the pluggable
// activation, then a linear readout to logits.
//   lin1: [HID x IMG]    (pre-activations), activation applied elementwise
//   lin2: [OUT x HIDF]   (logits)
// ---------------------------------------------------------------------------

struct Mlp {
    lin1: Linear,
    lin2: Linear,
}

impl Mlp {
    fn new(rng: &mut Rng) -> Self {
        Self {
            lin1: Linear::new(rng, IMG, HID),
            lin2: Linear::new(rng, HIDF, OUT),
        }
    }

    /// Forward for a batch of `b` samples: x [b x IMG] -> logits [b x OUT].
    /// `z1` [b x HID] (hidden pre-acts) and `h` [b x HIDF] (hidden post-acts)
    /// are scratch reused by `backward`.
    fn forward(&self, b: usize, x: &[f32], z1: &mut [f32], h: &mut [f32], logits: &mut [f32]) {
        self.lin1.forward(b, x, z1);
        let fo = ACT.fanout();
        for i in 0..b {
            for j in 0..HID {
                ACT.apply(z1[i * HID + j], &mut h[i * HIDF + j * fo..i * HIDF + (j + 1) * fo]);
            }
        }
        self.lin2.forward(b, h, logits);
    }

    /// Backward for a batch of `b` samples. Accumulates gradients (not yet
    /// mean-scaled) into the `g_*` buffers (caller zeroes them first, and
    /// `dh` as well). Returns the mean cross-entropy loss over the batch.
    fn backward(
        &self,
        b: usize,
        x: &[f32],
        z1: &[f32],
        h: &[f32],
        dh: &mut [f32],
        logits: &[f32],
        labels: &[u8],
        g_w1: &mut [f32],
        g_b1: &mut [f32],
        g_w2: &mut [f32],
        g_b2: &mut [f32],
    ) -> f32 {
        let fo = ACT.fanout();
        let mut loss = 0.0f32;
        for i in 0..b {
            let lo = &logits[i * OUT..(i + 1) * OUT];
            let hrow = &h[i * HIDF..(i + 1) * HIDF];
            let xrow = &x[i * IMG..(i + 1) * IMG];
            let drow = &mut dh[i * HIDF..(i + 1) * HIDF];
            let y = labels[i] as usize;

            let mut probs = [0.0f32; OUT];
            softmax_probs(lo, &mut probs);
            // p_y clamped so a saturated run reports a finite loss, not -ln 0 = inf.
            loss -= probs[y].max(1e-12).ln();

            // dL/dlogits = probs - one-hot(y); through the readout layer,
            // producing the hidden-layer gradient in `dh`.
            let mut dlogits = [0.0f32; OUT];
            for k in 0..OUT {
                dlogits[k] = probs[k] - f32::from(k == y);
            }
            self.lin2.backward_sample(hrow, &dlogits, g_w2, g_b2, Some(drow));

            // Activation-local gradient, then gradients for the input layer
            // (no input gradient needed — x is the raw input).
            let mut dz1 = [0.0f32; HID];
            for j in 0..HID {
                dz1[j] = ACT.back(
                    z1[i * HID + j],
                    &hrow[j * fo..j * fo + fo],
                    &drow[j * fo..j * fo + fo],
                );
            }
            self.lin1.backward_sample(xrow, &dz1, g_w1, g_b1, None);
        }
        loss / b as f32
    }
}

// ---------------------------------------------------------------------------
// Small numeric helpers.
// ---------------------------------------------------------------------------

/// Numerically stable softmax: `probs[k] = exp(lo[k]-max) / sum`.
/// `lo` must be one row of `OUT` logits.
fn softmax_probs(lo: &[f32], probs: &mut [f32]) {
    let max = lo.iter().fold(f32::MIN, |m, &l| m.max(l));
    let mut exps = [0.0f32; OUT];
    let mut sum = 0.0f32;
    for k in 0..lo.len() {
        let e = (lo[k] - max).exp();
        exps[k] = e;
        sum += e;
    }
    for k in 0..lo.len() {
        probs[k] = exps[k] / sum;
    }
}

/// Index of the largest element.
fn argmax(v: &[f32]) -> usize {
    v.iter()
        .enumerate()
        .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap())
        .unwrap()
        .0
}

/// Copies `b` samples into `xb`, normalized to `[-0.5, 0.5]`, where sample
/// `i` is taken from raw row `index(i)` of the u8 buffer `x`.
fn normalize_batch(x: &[u8], b: usize, xb: &mut [f32], index: impl Fn(usize) -> usize) {
    for i in 0..b {
        let off = index(i) * IMG;
        for k in 0..IMG {
            xb[i * IMG + k] = x[off + k] as f32 / 255.0 - 0.5;
        }
    }
}

/// Learning rate at global step `t` under cosine decay: full `LR` at
/// t = 0, smoothly down to 0 at t = `t_total`.
fn cosine_lr(t: u32, t_total: u32) -> f32 {
    let frac = (t as f32 / t_total as f32).min(1.0);
    LR * 0.5 * (1.0 + (std::f32::consts::PI * frac).cos())
}

// ---------------------------------------------------------------------------
// Scratch buffers, allocated once and reused across every step and pass.
// ---------------------------------------------------------------------------

struct Buffers {
    x: Vec<f32>,      // [BATCH x IMG]  normalized input
    z1: Vec<f32>,     // [BATCH x HID]  hidden pre-activations
    h: Vec<f32>,      // [BATCH x HIDF] hidden post-activations
    dh: Vec<f32>,     // [BATCH x HIDF] hidden gradient
    logits: Vec<f32>, // [BATCH x OUT]
    yb: Vec<u8>,      // [BATCH]        shuffled labels for the current batch
    g_w1: Vec<f32>,   // [HID x IMG]
    g_b1: Vec<f32>,   // [HID]
    g_w2: Vec<f32>,   // [OUT x HIDF]
    g_b2: Vec<f32>,   // [OUT]
}

impl Buffers {
    fn new() -> Self {
        Self {
            x: vec![0f32; BATCH * IMG],
            z1: vec![0f32; BATCH * HID],
            h: vec![0f32; BATCH * HIDF],
            dh: vec![0f32; BATCH * HIDF],
            logits: vec![0f32; BATCH * OUT],
            yb: vec![0u8; BATCH],
            g_w1: vec![0f32; HID * IMG],
            g_b1: vec![0f32; HID],
            g_w2: vec![0f32; OUT * HIDF],
            g_b2: vec![0f32; OUT],
        }
    }

    /// Zero the gradient + hidden-gradient buffers before a backward pass.
    fn zero_grads(&mut self) {
        self.g_w1.fill(0.0);
        self.g_b1.fill(0.0);
        self.g_w2.fill(0.0);
        self.g_b2.fill(0.0);
        self.dh.fill(0.0);
    }
}

// ---------------------------------------------------------------------------
// Full evaluation pass: mean cross-entropy loss and accuracy.
// ---------------------------------------------------------------------------

fn evaluate(model: &Mlp, x: &[u8], y: &[u8], bufs: &mut Buffers) -> (f32, f32) {
    let n = y.len();
    let mut loss = 0.0f64;
    let mut correct = 0usize;
    let mut probs = [0.0f32; OUT];
    for start in (0..n).step_by(BATCH) {
        let b = BATCH.min(n - start);
        normalize_batch(x, b, &mut bufs.x, |i| start + i);
        model.forward(b, &bufs.x, &mut bufs.z1, &mut bufs.h, &mut bufs.logits);
        for i in 0..b {
            let lo = &bufs.logits[i * OUT..(i + 1) * OUT];
            softmax_probs(lo, &mut probs);
            let lab = y[start + i] as usize;
            loss -= probs[lab].max(1e-12).ln() as f64; // -ln p_y
            if argmax(lo) == lab {
                correct += 1;
            }
        }
    }
    (loss as f32 / n as f32, correct as f32 / n as f32)
}

// ---------------------------------------------------------------------------
// One epoch of training: shuffle already applied to `order`. Returns the
// mean train loss and accuracy over the epoch. `t` is advanced in place.
// ---------------------------------------------------------------------------

fn train_epoch(
    model: &mut Mlp,
    bufs: &mut Buffers,
    x_train: &[u8],
    y_train: &[u8],
    order: &[usize],
    epoch: u32,
    t: &mut u32,
    t_total: u32,
) -> (f64, f64) {
    let steps_per_epoch = y_train.len() / BATCH;
    let mut epoch_loss = 0.0f64;
    let mut epoch_acc = 0.0f64;
    let mut last_pct = 0u32;

    for step in 0..steps_per_epoch {
        let row = step * BATCH;
        // Normalize + center the batch, and gather its labels, both from
        // the shuffled order (labels must follow the images).
        normalize_batch(x_train, BATCH, &mut bufs.x, |i| order[row + i]);
        for i in 0..BATCH {
            bufs.yb[i] = y_train[order[row + i]];
        }

        bufs.zero_grads();
        model.forward(BATCH, &bufs.x, &mut bufs.z1, &mut bufs.h, &mut bufs.logits);

        // Accuracy on this batch
        let mut correct = 0usize;
        for i in 0..BATCH {
            if argmax(&bufs.logits[i * OUT..(i + 1) * OUT]) == bufs.yb[i] as usize {
                correct += 1;
            }
        }

        let loss = model.backward(
            BATCH,
            &bufs.x,
            &bufs.z1,
            &bufs.h,
            &mut bufs.dh,
            &bufs.logits,
            &bufs.yb,
            &mut bufs.g_w1,
            &mut bufs.g_b1,
            &mut bufs.g_w2,
            &mut bufs.g_b2,
        );

        // Mean over batch, then Adam
        let inv = 1.0 / BATCH as f32;
        for g in bufs
            .g_w1
            .iter_mut()
            .chain(bufs.g_b1.iter_mut())
            .chain(bufs.g_w2.iter_mut())
            .chain(bufs.g_b2.iter_mut())
        {
            *g *= inv;
        }
        *t += 1;
        let lr = cosine_lr(*t, t_total);
        model.lin1.adam_update(*t, lr, &bufs.g_w1, &bufs.g_b1);
        model.lin2.adam_update(*t, lr, &bufs.g_w2, &bufs.g_b2);

        epoch_loss += loss as f64;
        epoch_acc += correct as f64 / BATCH as f64;

        // Progress line ~every 10% of the epoch (running averages)
        let done = (step + 1) as u32;
        let pct = done * 100 / steps_per_epoch as u32;
        if pct >= last_pct + 10 {
            last_pct = pct;
            println!(
                "epoch {epoch}  {pct:>3}%  loss {:.4}  acc {:.1}%",
                epoch_loss / done as f64,
                epoch_acc / done as f64 * 100.0
            );
        }
    }
    (epoch_loss / steps_per_epoch as f64, epoch_acc / steps_per_epoch as f64)
}

// ---------------------------------------------------------------------------

fn main() {
    let mut rng = Rng::new(0x5EED_BEEF);
    let x_train = load_images(TRAIN_IMG);
    let y_train = load_labels(TRAIN_LBL);
    let x_test = load_images(TEST_IMG);
    let y_test = load_labels(TEST_LBL);
    assert_eq!(x_train.len(), y_train.len() * IMG);
    assert_eq!(x_test.len(), y_test.len() * IMG);

    println!(
        "mnist-rs: 784 -> {} ({}) -> 10 (softmax) | Adam lr={LR} (cosine -> 0) | batch={BATCH} | {} epochs",
        HID, ACT.name(), EPOCHS
    );

    let mut model = Mlp::new(&mut rng);
    let mut bufs = Buffers::new();
    let (l0, a0) = evaluate(&model, &x_test, &y_test, &mut bufs);
    println!("initial weights: test loss {l0:.4}  acc {:.1}%", a0 * 100.0);

    let n = y_train.len();
    let steps_per_epoch = n / BATCH;
    let mut order: Vec<usize> = (0..n).collect();
    let t_total = steps_per_epoch as u32 * EPOCHS;
    let mut t: u32 = 0;

    for epoch in 1..=EPOCHS {
        rng.shuffle(&mut order);
        let t0 = Instant::now();
        let (train_loss, train_acc) =
            train_epoch(&mut model, &mut bufs, &x_train, &y_train, &order, epoch, &mut t, t_total);
        let secs = t0.elapsed().as_secs_f64();
        let lr_end = cosine_lr(t, t_total);
        println!(
            "epoch {epoch} done in {secs:.1}s | lr {lr_end:.6} | train loss {train_loss:.4}  acc {:.1}% | {:.0} it/s",
            train_acc * 100.0,
            steps_per_epoch as f64 / secs
        );
    }

    let (tl, ta) = evaluate(&model, &x_test, &y_test, &mut bufs);
    println!("after training:  test loss {tl:.4}  acc {:.1}%", ta * 100.0);
}
