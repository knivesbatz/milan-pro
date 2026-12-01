//! Buses: the channel layouts VST3 and CLAP effects run in, shared by Milan Pro and `milan-plugin-host.exe` (compiled
//! into both, as `ofx/proto.rs` is). Pure: no plug-in API types, only their numbers.
//!
//! A mixer node (an event, track, bus or the master) is mono, stereo, 5.1 or 7.1 (`project::AudioLayout`); its block
//! goes to the host as 1, 2, 6 or 8 interleaved channels in Milan's (FFmpeg's) order: L R C LFE BL BR SL SR (5.1:
//! L R C LFE Ls Rs, its surrounds where FFmpeg's "5.1" has BL BR). A mono node carries two equal channels in the mixer
//! and travels as one (their mean). The plug-in runs in the node's layout when it takes it (`Fit::Exact`); otherwise
//! as hosts commonly do (Nuendo, Pro Tools' multi-mono, REAPER's default pins): a stereo plug-in on 5.1 / 7.1 takes
//! the front pair and the rest passes through (`Fit::Front`); a mono-only plug-in runs once per channel
//! (`Fit::PerChannel`); a stereo-only plug-in on a mono node gets the mono signal on both inputs and gives the mean
//! of its outputs (`Fit::StereoOnMono`). Stereo is preferred over one-per-channel on 5.1 / 7.1 because a plug-in that
//! takes both is a stereo plug-in that also takes mono, and the LFE and centre should not be processed as if they
//! were music channels by default.
#![allow(dead_code)]

/// The node widths, narrowest first: mono, stereo, 5.1, 7.1.
pub const WIDTHS: [u32; 4] = [1, 2, 6, 8];

/// How a plug-in runs on a node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    /// In the node's own layout, every channel through its main bus.
    Exact,
    /// Its stereo bus on the front pair (L R); the other channels pass through unprocessed.
    Front,
    /// One mono instance per channel (multi-mono), all with the same parameters.
    PerChannel,
    /// A mono node through its stereo bus: the mono signal on both inputs, the mean of both outputs.
    StereoOnMono,
}

/// The layout's name ("5.1"), "N channels" for anything else.
pub fn name(ch: u32) -> String {
    match ch {
        1 => "mono".into(),
        2 => "stereo".into(),
        6 => "5.1".into(),
        8 => "7.1".into(),
        n => format!("{n} channels"),
    }
}

/// How a plug-in that takes the widths `accepts` runs on a node of `node` channels; None when it takes none that fits.
pub fn fit(accepts: impl Fn(u32) -> bool, node: u32) -> Option<Fit> {
    if accepts(node) {
        return Some(Fit::Exact);
    }
    match node {
        1 => accepts(2).then_some(Fit::StereoOnMono),
        2 => accepts(1).then_some(Fit::PerChannel),
        _ if accepts(2) => Some(Fit::Front),
        _ => accepts(1).then_some(Fit::PerChannel),
    }
}

impl Fit {
    /// (its main bus's channels, instances) on a node of `node` channels.
    pub fn shape(self, node: u32) -> (u32, u32) {
        match self {
            Fit::Exact => (node, 1),
            Fit::Front | Fit::StereoOnMono => (2, 1),
            Fit::PerChannel => (1, node),
        }
    }

    /// The fit `run` describes (`AOut::run`: node, bus, instances).
    pub fn of_run(run: (u32, u32, u32)) -> Option<Fit> {
        let (node, bus, copies) = run;
        [Fit::Exact, Fit::Front, Fit::PerChannel, Fit::StereoOnMono]
            .into_iter()
            .find(|f| node > 0 && f.shape(node) == (bus, copies) && fit_for(*f, node))
    }

    /// One line for the FX window: how it runs on this node.
    pub fn describe(self, node: u32) -> String {
        let l = name(node);
        match self {
            Fit::Exact => format!("Runs in {l}, the layout of what it is on."),
            Fit::Front => format!(
                "Runs in stereo on the front pair (L R): it does not take {l}. {} pass through unprocessed, kept in time.",
                if node == 6 { "C, LFE, Ls and Rs" } else { "C, LFE and the back and side channels" }
            ),
            Fit::PerChannel => format!("Runs as {node} mono instances, one per channel: it takes mono, not {l}."),
            Fit::StereoOnMono => {
                "Runs in stereo on this mono node (it does not take mono): the signal on both inputs, the mean of its outputs.".into()
            }
        }
    }
}

/// `f` is one a node of `node` channels can have.
fn fit_for(f: Fit, node: u32) -> bool {
    match f {
        Fit::Exact => true,
        Fit::Front => node > 2,
        Fit::PerChannel => node >= 2,
        Fit::StereoOnMono => node == 1,
    }
}

/// The Plug-In Manager's column: the layouts it takes ("mono, stereo, 5.1, 7.1"); an older scan's empty list is
/// stereo.
pub fn list(layouts: &[u32]) -> String {
    if layouts.is_empty() {
        return "stereo".into();
    }
    layouts.iter().map(|&w| name(w)).collect::<Vec<_>>().join(", ")
}

// ---------------------------------------------------------------- VST3 speaker arrangements

/// VST3 speaker bits (`Steinberg::Vst::kSpeaker*`): their bit numbers.
pub mod speaker {
    pub const L: u32 = 0;
    pub const R: u32 = 1;
    pub const C: u32 = 2;
    pub const LFE: u32 = 3;
    /// Left / right surround: 5.1's surrounds; in 7.1 (`k71Music` = `k71CineSideFill`) the rear pair.
    pub const LS: u32 = 4;
    pub const RS: u32 = 5;
    /// Side left / right: 7.1's side pair.
    pub const SL: u32 = 9;
    pub const SR: u32 = 10;
    pub const M: u32 = 19;
}

/// The VST3 speaker arrangement Milan asks for on a node of `node` channels: `kMono`, `kStereo`, `k51`, `k71Music`
/// (L R C Lfe Ls Rs Sl Sr: SMPTE / ITU 7.1 with the rear and side pairs, what FFmpeg's "7.1" is; not
/// `k71CineFullFront`, whose Lc / Rc are front-centre speakers Milan has none of).
pub fn vst3_arrangement(node: u32) -> Option<u64> {
    use speaker::*;
    let bits: &[u32] = match node {
        1 => &[M],
        2 => &[L, R],
        6 => &[L, R, C, LFE, LS, RS],
        8 => &[L, R, C, LFE, LS, RS, SL, SR],
        _ => return None,
    };
    Some(bits.iter().fold(0u64, |a, b| a | 1 << b))
}

/// The Milan channel of each channel of VST3 arrangement `arr` (its channels are its speakers in bit order) on a
/// node of `node` channels; None when a speaker has no place there or two land on one.
pub fn vst3_order(arr: u64, node: u32) -> Option<Vec<usize>> {
    use speaker::*;
    let mut out = Vec::new();
    for bit in (0..64).filter(|b| arr & (1u64 << b) != 0) {
        let c = match (node, bit) {
            (1, M) => 0,
            (_, L) if node >= 2 => 0,
            (_, R) if node >= 2 => 1,
            (6 | 8, C) => 2,
            (6 | 8, LFE) => 3,
            (6 | 8, LS) => 4,
            (6 | 8, RS) => 5,
            // A 5.1 made with the side pair (Sl Sr for Ls Rs) still goes to the surrounds.
            (6, SL) => 4,
            (6, SR) => 5,
            (8, SL) => 6,
            (8, SR) => 7,
            _ => return None,
        };
        out.push(c);
    }
    permutation(out, node)
}

// ---------------------------------------------------------------- CLAP ports and the surround extension

/// CLAP surround channel ids (`CLAP_SURROUND_*`), the same numbers as WAVEFORMATEXTENSIBLE's speaker bits.
pub mod clap_ch {
    pub const FL: u8 = 0;
    pub const FR: u8 = 1;
    pub const FC: u8 = 2;
    pub const LFE: u8 = 3;
    pub const BL: u8 = 4;
    pub const BR: u8 = 5;
    pub const SL: u8 = 9;
    pub const SR: u8 = 10;
}

/// The CLAP channel map Milan asks for on a 5.1 / 7.1 node (`clap.configurable-audio-ports`, the surround mask).
pub fn clap_map(node: u32) -> Option<&'static [u8]> {
    use clap_ch::*;
    match node {
        6 => Some(&[FL, FR, FC, LFE, BL, BR]),
        8 => Some(&[FL, FR, FC, LFE, BL, BR, SL, SR]),
        _ => None,
    }
}

/// A channel mask of `map` (`clap_plugin_surround.is_channel_mask_supported`).
pub fn clap_mask(map: &[u8]) -> u64 {
    map.iter().fold(0u64, |a, &c| a | 1u64 << c)
}

/// The Milan channel of each channel of a CLAP surround port with channel map `map` on a node of `node` channels.
pub fn clap_order(map: &[u8], node: u32) -> Option<Vec<usize>> {
    use clap_ch::*;
    let mut out = Vec::new();
    for &id in map {
        let c = match (node, id) {
            (_, FL) if node >= 2 => 0,
            (_, FR) if node >= 2 => 1,
            (6 | 8, FC) => 2,
            (6 | 8, LFE) => 3,
            (6 | 8, BL) => 4,
            (6 | 8, BR) => 5,
            // 5.1 with side surrounds (FFmpeg's "5.1(side)") is the same room to Milan.
            (6, SL) => 4,
            (6, SR) => 5,
            (8, SL) => 6,
            (8, SR) => 7,
            _ => return None,
        };
        out.push(c);
    }
    permutation(out, node)
}

// ---------------------------------------------------------------- blocks (the host)

/// The plug-in's channel k of the node frames `input` (`node` channels each): node channel `order[k]`, into `bufs[k]`.
pub fn gather(input: &[f32], node: usize, order: &[usize], bufs: &mut [Vec<f32>]) {
    for (b, &c) in bufs.iter_mut().zip(order) {
        b.clear();
        b.extend(input.chunks_exact(node).map(|f| f[c]));
    }
}

/// The node's output of a block: what each instance gives back, by node channel (the mean when two give one, as
/// `Fit::StereoOnMono` does); a channel none gives back passes through.
pub struct Scatter {
    acc: Vec<f32>,
    count: [u32; 8],
    node: usize,
}

impl Scatter {
    pub fn new(frames: usize, node: usize) -> Scatter {
        Scatter { acc: vec![0.0; frames * node], count: [0; 8], node }
    }

    /// The plug-in's output channel k (`bufs[k]`) onto node channel `order[k]`.
    pub fn add(&mut self, order: &[usize], bufs: &[Vec<f32>]) {
        for (b, &c) in bufs.iter().zip(order) {
            for (f, x) in self.acc.chunks_exact_mut(self.node).zip(b) {
                f[c] += x;
            }
            self.count[c] += 1;
        }
    }

    /// The node frames out: where no instance wrote, `input`'s through `through` (delayed by the plug-in's latency,
    /// so the channels it does not process stay aligned with those it does).
    pub fn finish(self, input: &[f32], output: &mut [f32], through: &mut Through, latency: usize) {
        let w = self.node;
        if through.lines.len() != w || through.len != latency {
            *through = Through { len: latency, lines: vec![vec![0.0; latency]; w], pos: 0 };
        }
        for ((o, i), a) in output.chunks_exact_mut(w).zip(input.chunks_exact(w)).zip(self.acc.chunks_exact(w)) {
            let pos = through.pos;
            for c in 0..w {
                o[c] = match self.count[c] {
                    0 if latency == 0 => i[c],
                    0 => std::mem::replace(&mut through.lines[c][pos], i[c]),
                    1 => a[c],
                    k => a[c] / k as f32,
                };
            }
            if latency > 0 {
                through.pos = (pos + 1) % latency;
            }
        }
    }
}

/// The delay lines of the channels a plug-in does not process (`Fit::Front`'s), its latency long; they start silent
/// again with the instance (`Default`).
#[derive(Default)]
pub struct Through {
    len: usize,
    lines: Vec<Vec<f32>>,
    pos: usize,
}

/// `order` when it puts each of the node's channels in exactly once.
fn permutation(order: Vec<usize>, node: u32) -> Option<Vec<usize>> {
    let mut seen = [false; 8];
    if order.len() != node as usize {
        return None;
    }
    for &c in &order {
        if c >= node as usize || std::mem::replace(&mut seen[c], true) {
            return None;
        }
    }
    Some(order)
}
