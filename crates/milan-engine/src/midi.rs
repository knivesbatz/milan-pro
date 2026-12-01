//! R59: MIDI timecode and clock (Options › Timecode, Preferences › MIDI and › Sync). While the timeline plays, Generate
//! MIDI Timecode sends MTC (a full-frame message where playback starts or jumps, then four quarter-frame messages a
//! frame) and Generate MIDI Clock sends 24 clocks a beat at the ruler's tempo (Song Position Pointer and Start or
//! Continue first, Stop at the end); Trigger from MIDI Timecode reads MTC on an input port and the app chases it.
//! The encoders, the decoder and the `Scheduler` that turns the transport into messages are pure and tested without
//! a device; ports are opened through `midir` (WinMM on Windows) only by `MidiSync::start` and `MtcInput::open`,
//! which the app calls only with devices on (never headless or in the screenshot harness).
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use serde::{Deserialize, Serialize};

// ---- Timecode ----

/// MTC's four frame rates (the rate code it sends in quarter-frame piece 7 and the full-frame message).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MtcRate {
    Fps24,
    Fps25,
    /// 29.97 fps drop-frame.
    Fps2997Drop,
    #[default]
    Fps30,
}

impl MtcRate {
    pub const ALL: [MtcRate; 4] = [MtcRate::Fps24, MtcRate::Fps25, MtcRate::Fps2997Drop, MtcRate::Fps30];

    pub fn name(self) -> &'static str {
        match self {
            MtcRate::Fps24 => "SMPTE Film Sync (24 fps)",
            MtcRate::Fps25 => "SMPTE EBU (25 fps)",
            MtcRate::Fps2997Drop => "SMPTE Drop Frame (29.97 fps)",
            MtcRate::Fps30 => "SMPTE Non-Drop Frame (30 fps)",
        }
    }

    pub fn code(self) -> u8 {
        self as u8
    }

    pub fn from_code(c: u8) -> Self {
        Self::ALL[(c & 3) as usize]
    }

    /// Frames a second, as played.
    pub fn fps(self) -> f64 {
        match self {
            MtcRate::Fps24 => 24.0,
            MtcRate::Fps25 => 25.0,
            MtcRate::Fps2997Drop => 30_000.0 / 1001.0,
            MtcRate::Fps30 => 30.0,
        }
    }

    /// Frames a timecode second counts.
    fn base(self) -> u32 {
        match self {
            MtcRate::Fps24 => 24,
            MtcRate::Fps25 => 25,
            _ => 30,
        }
    }
}

/// Hours, minutes, seconds, frames.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Timecode {
    pub h: u8,
    pub m: u8,
    pub s: u8,
    pub f: u8,
}

impl Timecode {
    /// "01:02:03:04" (";" before the frames at drop-frame).
    pub fn text(self, rate: MtcRate) -> String {
        let sep = if rate == MtcRate::Fps2997Drop { ';' } else { ':' };
        format!("{:02}:{:02}:{:02}{sep}{:02}", self.h, self.m, self.s, self.f)
    }

    /// The frame count it names (drop-frame skips frames 0 and 1 of each minute but every tenth).
    pub fn frame(self, rate: MtcRate) -> u64 {
        let b = rate.base() as u64;
        let (h, m, s, f) = (self.h as u64, self.m as u64, self.s as u64, self.f as u64);
        let n = ((h * 60 + m) * 60 + s) * b + f;
        if rate == MtcRate::Fps2997Drop {
            let minutes = h * 60 + m;
            n - 2 * (minutes - minutes / 10)
        } else {
            n
        }
    }

    pub fn of_frame(n: u64, rate: MtcRate) -> Timecode {
        let b = rate.base() as u64;
        let n = if rate == MtcRate::Fps2997Drop {
            let (d, m) = (n / 17_982, n % 17_982);
            n + 18 * d + if m < 2 { 0 } else { 2 * ((m - 2) / 1798) }
        } else {
            n
        };
        Timecode { h: ((n / (b * 3600)) % 24) as u8, m: ((n / (b * 60)) % 60) as u8, s: ((n / b) % 60) as u8, f: (n % b) as u8 }
    }

    /// The frame playing at `t` seconds.
    pub fn at(t: f64, rate: MtcRate) -> Timecode {
        Self::of_frame((t.max(0.0) * rate.fps() + 1e-6).floor() as u64, rate)
    }

    /// Seconds at the start of this frame.
    pub fn seconds(self, rate: MtcRate) -> f64 {
        self.frame(rate) as f64 / rate.fps()
    }
}

/// The full-frame SysEx: F0 7F 7F 01 01 hh mm ss ff F7, the rate code in hh's bits 5-6.
pub fn full_frame(tc: Timecode, rate: MtcRate) -> Vec<u8> {
    vec![0xF0, 0x7F, 0x7F, 0x01, 0x01, (rate.code() << 5) | (tc.h & 0x1F), tc.m, tc.s, tc.f, 0xF7]
}

/// Quarter-frame message `piece` (0-7) of `tc`: F1 then the piece number in the high nibble and a nibble of frames,
/// seconds, minutes or hours (low first); piece 7 also carries the rate code.
pub fn quarter_frame(tc: Timecode, rate: MtcRate, piece: u8) -> [u8; 2] {
    let v = match piece & 7 {
        0 => tc.f & 0xF,
        1 => tc.f >> 4,
        2 => tc.s & 0xF,
        3 => tc.s >> 4,
        4 => tc.m & 0xF,
        5 => tc.m >> 4,
        6 => tc.h & 0xF,
        _ => ((tc.h >> 4) & 1) | (rate.code() << 1),
    };
    [0xF1, ((piece & 7) << 4) | (v & 0xF)]
}

// ---- Clock ----

/// MIDI clocks a quarter note.
pub const PPQN: f64 = 24.0;

/// The Song Position Pointer at `t` seconds at `bpm`: sixteenth notes from the start, 14 bits.
pub fn song_position(t: f64, bpm: f64) -> u16 {
    ((t.max(0.0) * bpm / 60.0 * 4.0 + 1e-9).floor() as u32).min(0x3FFF) as u16
}

/// The time of a Song Position Pointer (where a clocked receiver resumes).
pub fn song_position_seconds(spp: u16, bpm: f64) -> f64 {
    spp as f64 / 4.0 * 60.0 / bpm
}

/// Measures.beats.ticks of the clock at `t` (the time display's MIDI Clock Out): 1-based measures and beats, ticks in
/// 1/24 beat as MIDI counts them.
pub fn clock_text(t: f64, bpm: f64, beats_per_measure: u32) -> String {
    let ticks = (t.max(0.0) * bpm / 60.0 * PPQN + 1e-9).floor() as u64;
    let (beat, tick) = (ticks / 24, ticks % 24);
    let bpmes = beats_per_measure.max(1) as u64;
    format!("{}.{}.{:02}", beat / bpmes + 1, beat % bpmes + 1, tick)
}

// ---- What to send while the transport moves ----

/// The transport at one moment: playing or not, and the timeline time (seconds).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Snapshot {
    pub playing: bool,
    pub time: f64,
}

/// Turns snapshots of the transport, taken often, into the MIDI messages due since the last one: MTC (`mtc`) and/or
/// clock (`clock`, at the tempo `bpm`). A start or a jump (back, or more than a quarter second on) sends a full frame
/// and SPP + Start (at 0) / Continue; a stop sends clock Stop. Messages come in time order, quarter frames and clocks
/// interleaved, each with its timeline time.
#[derive(Clone, Debug)]
pub struct Scheduler {
    pub mtc: Option<MtcRate>,
    pub clock: bool,
    pub bpm: f64,
    /// The timeline time up to which messages were sent, while playing.
    last: Option<f64>,
}

/// A jump this far ahead between snapshots is a locate, not playback.
const JUMP: f64 = 0.25;

impl Scheduler {
    pub fn new(mtc: Option<MtcRate>, clock: bool, bpm: f64) -> Self {
        Scheduler { mtc, clock, bpm: if bpm > 0.0 { bpm } else { 120.0 }, last: None }
    }

    fn start(&mut self, t: f64, out: &mut Vec<(f64, Vec<u8>)>) {
        if let Some(rate) = self.mtc {
            out.push((t, full_frame(Timecode::at(t, rate), rate)));
        }
        if self.clock {
            let spp = song_position(t, self.bpm);
            out.push((t, vec![0xF2, (spp & 0x7F) as u8, (spp >> 7) as u8]));
            out.push((t, vec![if spp == 0 { 0xFA } else { 0xFB }]));
        }
        // Quarter frames go on from where playback is; clocks catch up from the song position (a sixteenth at most:
        // past the SPP's 14 bits, where it is clamped, they start where playback is).
        let spp = song_position_seconds(song_position(t, self.bpm), self.bpm).min(t);
        let spp = if t - spp > 15.0 / self.bpm + 1e-6 { t } else { spp };
        self.due((t, spp), t, out);
        self.last = Some(t);
    }

    /// Quarter frames with times in [from.0, t) and clocks in [from.1, t), in time order.
    fn due(&self, from: (f64, f64), t: f64, out: &mut Vec<(f64, Vec<u8>)>) {
        let mut msgs = Vec::new();
        // Indexes k with k / per in [from, t).
        let span = |from: f64, per: f64| (((from * per) - 1e-6).ceil().max(0.0) as i64)..(((t * per) - 1e-6).ceil().max(0.0) as i64);
        if let Some(rate) = self.mtc {
            let q = rate.fps() * 4.0;
            for k in span(from.0, q) {
                // Piece k mod 8 of the timecode of the even frame the cycle started on.
                let (piece, frame) = ((k % 8) as u8, (k / 8 * 2) as u64);
                msgs.push((k as f64 / q, quarter_frame(Timecode::of_frame(frame, rate), rate, piece).to_vec()));
            }
        }
        if self.clock {
            let c = self.bpm / 60.0 * PPQN;
            msgs.extend(span(from.1, c).map(|k| (k as f64 / c, vec![0xF8])));
        }
        msgs.sort_by(|x, y| x.0.total_cmp(&y.0));
        out.extend(msgs);
    }

    /// The messages due at snapshot `s`, with their timeline times.
    pub fn step(&mut self, s: Snapshot) -> Vec<(f64, Vec<u8>)> {
        let mut out = Vec::new();
        match (self.last, s.playing) {
            (None, true) => self.start(s.time, &mut out),
            (Some(l), true) if s.time < l - 1e-9 || s.time - l > JUMP => {
                if self.clock {
                    out.push((l, vec![0xFC]));
                }
                self.start(s.time, &mut out);
            }
            (Some(l), true) => {
                self.due((l, l), s.time, &mut out);
                self.last = Some(s.time);
            }
            (Some(l), false) => {
                if self.clock {
                    out.push((l, vec![0xFC]));
                }
                self.last = None;
            }
            (None, false) => {}
        }
        out
    }
}

// ---- Reading MTC ----

/// What incoming MTC says: the timecode position (seconds) at a moment of the reader's clock (`at`), the rate, and
/// whether quarter frames are running (playback) or a full frame only located.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Chase {
    pub position: f64,
    pub at: f64,
    pub rate: MtcRate,
    pub running: bool,
}

impl Chase {
    /// The position now (`now` on the reader's clock): moving on while running.
    pub fn position_at(&self, now: f64) -> f64 {
        if self.running { self.position + (now - self.at).max(0.0) } else { self.position }
    }
}

/// Decodes MTC: full-frame SysEx locates; eight quarter frames in a row, piece 0 to 7, make a timecode. The time of
/// piece 7's arrival is the coded frame plus 1.75 frames (piece 0 went out at the coded frame's start).
#[derive(Clone, Debug, Default)]
pub struct MtcReader {
    pieces: [u8; 8],
    /// The next piece expected (pieces 0..next arrived in order).
    next: u8,
    pub chase: Option<Chase>,
    /// The reader's clock at the last quarter frame.
    last_quarter: Option<f64>,
}

impl MtcReader {
    /// Take message `msg`, received at `now` (seconds on the reader's clock). True when it moved the chase.
    pub fn feed(&mut self, msg: &[u8], now: f64) -> bool {
        match msg {
            [0xF0, 0x7F, _, 0x01, 0x01, hh, mm, ss, ff, 0xF7] => {
                let rate = MtcRate::from_code(hh >> 5);
                let tc = Timecode { h: hh & 0x1F, m: *mm, s: *ss, f: *ff };
                self.chase = Some(Chase { position: tc.seconds(rate), at: now, rate, running: false });
                self.next = 0;
                true
            }
            [0xF1, d] => {
                let (piece, v) = ((d >> 4) & 7, d & 0xF);
                self.last_quarter = Some(now);
                if piece != self.next {
                    // Out of step (a dropped message, or a start mid-cycle): wait for the next piece 0.
                    self.next = 0;
                    if piece != 0 {
                        return false;
                    }
                }
                self.pieces[piece as usize] = v;
                self.next = piece + 1;
                if piece < 7 {
                    return false;
                }
                self.next = 0;
                let p = &self.pieces;
                let rate = MtcRate::from_code(p[7] >> 1);
                let tc = Timecode { f: p[0] | (p[1] << 4), s: p[2] | (p[3] << 4), m: p[4] | (p[5] << 4), h: p[6] | ((p[7] & 1) << 4) };
                self.chase = Some(Chase { position: tc.seconds(rate) + 1.75 / rate.fps(), at: now, rate, running: true });
                true
            }
            _ => false,
        }
    }

    /// No quarter frame for `timeout` seconds (the Sync page's freewheel): the sender stopped.
    pub fn stalled(&mut self, now: f64, timeout: f64) -> bool {
        let stalled = self.last_quarter.is_none_or(|q| now - q > timeout);
        if stalled {
            if let Some(c) = &mut self.chase {
                if c.running {
                    *c = Chase { position: c.position_at(c.at + timeout.min(now - c.at)), at: now, running: false, ..*c };
                }
            }
        }
        stalled
    }
}

// ---- Preferences ----

/// Preferences › MIDI and › Sync, and Options › Timecode's three switches.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MidiPrefs {
    /// Preferences › MIDI: ports not offered on the Sync page.
    pub off_outputs: Vec<String>,
    pub off_inputs: Vec<String>,
    /// Preferences › Sync: Generate MIDI Timecode's output port and frame rate; Generate MIDI Clock's output port;
    /// Trigger from MIDI Timecode's input port and how long playback freewheels when the timecode stops (frames).
    pub mtc_out: Option<String>,
    pub mtc_rate: MtcRate,
    pub clock_out: Option<String>,
    pub mtc_in: Option<String>,
    pub freewheel_frames: u32,
    /// Options › Timecode › Generate MIDI Timecode, Generate MIDI Clock, Trigger from MIDI Timecode.
    pub generate_mtc: bool,
    pub generate_clock: bool,
    pub trigger_mtc: bool,
}

impl Default for MidiPrefs {
    fn default() -> Self {
        Self {
            off_outputs: Vec::new(),
            off_inputs: Vec::new(),
            mtc_out: None,
            mtc_rate: MtcRate::Fps30,
            clock_out: None,
            mtc_in: None,
            freewheel_frames: 10,
            generate_mtc: false,
            generate_clock: false,
            trigger_mtc: false,
        }
    }
}

// ---- Ports ----

pub(crate) const CLIENT: &str = "Milan Pro";

/// The MIDI output ports' names (none without a MIDI system). Lists, opens nothing.
pub fn output_ports() -> Vec<String> {
    midir::MidiOutput::new(CLIENT).map(|o| o.ports().iter().filter_map(|p| o.port_name(p).ok()).collect()).unwrap_or_default()
}

/// The MIDI input ports' names.
pub fn input_ports() -> Vec<String> {
    midir::MidiInput::new(CLIENT).map(|i| i.ports().iter().filter_map(|p| i.port_name(p).ok()).collect()).unwrap_or_default()
}

/// The transport the app shares with the sending thread: (playing, timeline time, when it was set).
#[derive(Debug)]
pub struct Transport(Mutex<(bool, f64, Instant)>);

impl Default for Transport {
    fn default() -> Self {
        Transport(Mutex::new((false, 0.0, Instant::now())))
    }
}

impl Transport {
    pub fn set(&self, playing: bool, time: f64) {
        *self.0.lock().unwrap() = (playing, time, Instant::now());
    }

    /// Now: the last time set, moved on by the wall clock while playing.
    pub fn now(&self) -> Snapshot {
        let (playing, time, at) = *self.0.lock().unwrap();
        Snapshot { playing, time: if playing { time + at.elapsed().as_secs_f64() } else { time } }
    }
}

/// Generate MIDI Timecode / Clock: a "milan-midi" thread sends what the `Scheduler` says to the ports, about once a
/// millisecond, until dropped.
pub struct MidiSync {
    pub transport: Arc<Transport>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
    /// The last message sent (the time display's MIDI Timecode Out and MIDI Clock Out show from it).
    pub sent: Arc<Mutex<Option<f64>>>,
}

impl MidiSync {
    /// Open `mtc` (port, rate) and/or `clock` (port) and start sending at tempo `bpm`. An error names a port that is
    /// not there or will not open.
    pub fn start(mtc: Option<(String, MtcRate)>, clock: Option<String>, bpm: f64) -> Result<Self, String> {
        let mut conns: BTreeMap<String, midir::MidiOutputConnection> = BTreeMap::new();
        for name in mtc.iter().map(|m| &m.0).chain(clock.iter()) {
            if conns.contains_key(name) {
                continue;
            }
            let out = midir::MidiOutput::new(CLIENT).map_err(|e| format!("MIDI is not available: {e}"))?;
            let port = out.ports().into_iter().find(|p| out.port_name(p).ok().as_deref() == Some(name.as_str()));
            let port = port.ok_or_else(|| format!("The MIDI output port \"{name}\" is not there."))?;
            let c = out.connect(&port, "milan-sync").map_err(|e| format!("Cannot open the MIDI output port \"{name}\": {e}"))?;
            conns.insert(name.clone(), c);
        }
        let (transport, stop, sent) = (Arc::new(Transport::default()), Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(None)));
        let (tr, st, se) = (transport.clone(), stop.clone(), sent.clone());
        let (mtc_port, clock_port) = (mtc.as_ref().map(|m| m.0.clone()), clock.clone());
        let mut mtc_sched = mtc.map(|m| Scheduler::new(Some(m.1), false, bpm));
        let mut clock_sched = clock.map(|_| Scheduler::new(None, true, bpm));
        let thread = std::thread::Builder::new()
            .name("milan-midi".into())
            .spawn(move || {
                while !st.load(Relaxed) {
                    let s = tr.now();
                    for (sched, port) in [(&mut mtc_sched, &mtc_port), (&mut clock_sched, &clock_port)] {
                        let (Some(sched), Some(port)) = (sched.as_mut(), port) else { continue };
                        for (t, m) in sched.step(s) {
                            if let Some(c) = conns.get_mut(port) {
                                let _ = c.send(&m);
                            }
                            *se.lock().unwrap() = Some(t);
                        }
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
                // Stopped while playing: clocked receivers stop too.
                if let (Some(sched), Some(port)) = (clock_sched.as_mut(), &clock_port) {
                    for (_, m) in sched.step(Snapshot { playing: false, time: 0.0 }) {
                        if let Some(c) = conns.get_mut(port) {
                            let _ = c.send(&m);
                        }
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(MidiSync { transport, stop, thread: Some(thread), sent })
    }
}

impl Drop for MidiSync {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Trigger from MIDI Timecode: an input port whose MTC feeds an `MtcReader` (its clock: seconds since `epoch`).
pub struct MtcInput {
    _conn: midir::MidiInputConnection<()>,
    pub reader: Arc<Mutex<MtcReader>>,
    pub epoch: Instant,
}

impl MtcInput {
    pub fn open(name: &str) -> Result<Self, String> {
        let mut input = midir::MidiInput::new(CLIENT).map_err(|e| format!("MIDI is not available: {e}"))?;
        input.ignore(midir::Ignore::ActiveSense);
        let port = input.ports().into_iter().find(|p| input.port_name(p).ok().as_deref() == Some(name));
        let port = port.ok_or_else(|| format!("The MIDI input port \"{name}\" is not there."))?;
        let (reader, epoch) = (Arc::new(Mutex::new(MtcReader::default())), Instant::now());
        let r = reader.clone();
        let conn = input
            .connect(&port, "milan-mtc-in", move |_, msg, _| _ = r.lock().unwrap().feed(msg, epoch.elapsed().as_secs_f64()), ())
            .map_err(|e| format!("Cannot open the MIDI input port \"{name}\": {e}"))?;
        Ok(MtcInput { _conn: conn, reader, epoch })
    }

    /// Seconds on the reader's clock now.
    pub fn now(&self) -> f64 {
        self.epoch.elapsed().as_secs_f64()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Timecodes and frame counts both ways at every rate, drop-frame skipping frames 0 and 1 of each minute but every
    /// tenth; the text uses ";" at drop-frame.
    #[test]
    fn timecode_frames_both_ways() {
        for rate in MtcRate::ALL {
            for n in [0u64, 1, 29, 1799, 1800, 1801, 17_981, 17_982, 17_983, 107_892, 2_589_407] {
                let day = if rate == MtcRate::Fps2997Drop { 2_589_408 } else { rate.base() as u64 * 86_400 };
                assert_eq!(Timecode::of_frame(n, rate).frame(rate), n % day, "{rate:?} {n}");
            }
        }
        let df = MtcRate::Fps2997Drop;
        assert_eq!(Timecode::of_frame(1800, df), Timecode { h: 0, m: 1, s: 0, f: 2 }, "00:01:00;00 and ;01 are skipped");
        assert_eq!(Timecode::of_frame(17_982, df), Timecode { h: 0, m: 10, s: 0, f: 0 }, "every tenth minute keeps them");
        assert_eq!(Timecode::of_frame(107_892, df).text(df), "01:00:00;00");
        assert_eq!(Timecode::at(3661.5, MtcRate::Fps25).text(MtcRate::Fps25), "01:01:01:12");
        assert_eq!(Timecode::at(10.0, MtcRate::Fps24), Timecode { h: 0, m: 0, s: 10, f: 0 });
        assert!((Timecode { h: 1, m: 0, s: 0, f: 0 }.seconds(df) - 3600.0 * 1.0).abs() < 0.004, "drop-frame stays on the clock");
    }

    /// The full frame and the eight quarter frames of 01:23:45:12 at 25 fps, byte for byte (MTC 1.0).
    #[test]
    fn mtc_messages_byte_for_byte() {
        let tc = Timecode { h: 1, m: 23, s: 45, f: 12 };
        let r = MtcRate::Fps25;
        assert_eq!(full_frame(tc, r), [0xF0, 0x7F, 0x7F, 0x01, 0x01, 0x21, 23, 45, 12, 0xF7]);
        let q: Vec<u8> = (0..8).map(|p| quarter_frame(tc, r, p)[1]).collect();
        assert_eq!(q, [0x0C, 0x10, 0x2D, 0x32, 0x47, 0x51, 0x61, 0x72]);
        assert!((0..8).all(|p| quarter_frame(tc, r, p)[0] == 0xF1));
        // Hour 17 at 30 fps: the hour's high bit and rate code 3 in piece 7.
        assert_eq!(quarter_frame(Timecode { h: 17, ..tc }, MtcRate::Fps30, 7), [0xF1, 0x77]);
    }

    /// The reader gets back what the scheduler sends: a full frame locates, eight quarter frames in a row give the
    /// time (piece 7's arrival is the coded frame + 1.75 frames), a piece out of step waits for the next piece 0, a
    /// stall stops the chase where it was.
    #[test]
    fn reader_decodes_what_the_scheduler_sends() {
        for rate in MtcRate::ALL {
            let mut s = Scheduler::new(Some(rate), false, 120.0);
            let mut r = MtcReader::default();
            let start = 3725.0;
            let mut t = start;
            let mut first = true;
            let mut checked = 0;
            while t < start + 2.0 {
                for (at, m) in s.step(Snapshot { playing: true, time: t }) {
                    // Received at the moment it was due (timeline time as the reader's clock).
                    let moved = r.feed(&m, at);
                    let c = r.chase.unwrap();
                    if first {
                        assert!(moved && !c.running && (c.position - Timecode::at(start, rate).seconds(rate)).abs() < 1e-9, "{rate:?}");
                        first = false;
                    } else if moved {
                        assert!(c.running && (c.position - at).abs() < 1.0 / rate.fps(), "{rate:?}: {} at {at}", c.position);
                        checked += 1;
                    }
                }
                t += 0.001;
            }
            assert!(checked >= 7, "{rate:?}: {checked} timecodes in 2 s");
            assert!(!r.stalled(start + 2.0, 0.5));
            assert!(r.stalled(start + 3.0, 0.5) && !r.chase.unwrap().running);
        }
        // Out of step: pieces 3..7 alone give nothing.
        let mut r = MtcReader::default();
        let tc = Timecode { h: 0, m: 0, s: 5, f: 0 };
        for p in 3..8 {
            assert!(!r.feed(&quarter_frame(tc, MtcRate::Fps30, p), 0.0));
        }
        assert!(r.chase.is_none());
        for p in 0..8 {
            r.feed(&quarter_frame(tc, MtcRate::Fps30, p), 1.0);
        }
        assert!((r.chase.unwrap().position - (5.0 + 1.75 / 30.0)).abs() < 1e-9);
        assert!((r.chase.unwrap().position_at(1.5) - (5.5 + 1.75 / 30.0)).abs() < 1e-9);
    }

    /// One second of playback stepped every millisecond (and in uneven steps): four quarter frames a frame at every
    /// rate, 24 clocks a beat, pieces cycling 0-7 from even frames, Start at 0 / SPP + Continue elsewhere, a jump
    /// relocates, a stop sends Stop.
    #[test]
    fn scheduler_sends_quarter_frames_and_clocks_on_time() {
        for rate in MtcRate::ALL {
            for step in [0.001, 0.0137] {
                let mut s = Scheduler::new(Some(rate), true, 100.0);
                let mut all = Vec::new();
                let mut t = 0.0;
                while t < 1.0 - 1e-9 {
                    all.extend(s.step(Snapshot { playing: true, time: t }));
                    t += step;
                }
                all.extend(s.step(Snapshot { playing: true, time: 1.0 }));
                let quarters: Vec<_> = all.iter().filter(|m| m.1[0] == 0xF1).collect();
                let clocks: Vec<_> = all.iter().filter(|m| m.1 == [0xF8]).collect();
                assert_eq!(quarters.len(), (rate.fps() * 4.0).ceil() as usize, "{rate:?} {step}");
                assert_eq!(clocks.len(), (100.0 / 60.0 * 24.0_f64).ceil() as usize, "{rate:?} {step}");
                assert_eq!((all[0].1[0], all[1].1.as_slice(), all[2].1.as_slice()), (0xF0, &[0xF2, 0, 0][..], &[0xFA][..]));
                assert!(all.windows(2).all(|w| w[0].0 <= w[1].0), "in time order");
                for (k, q) in quarters.iter().enumerate() {
                    assert_eq!(q.1[1] >> 4, (k % 8) as u8);
                    assert!((q.0 - k as f64 / (rate.fps() * 4.0)).abs() < 1e-9);
                }
                for (k, c) in clocks.iter().enumerate() {
                    assert!((c.0 - k as f64 * 60.0 / 100.0 / 24.0).abs() < 1e-9);
                }
                // Back to 0.5 s: Stop, a full frame of 0.5 s, SPP 3 (sixteenths at 100 bpm = 0.15 s), Continue.
                let jump = s.step(Snapshot { playing: true, time: 0.5 });
                let kinds: Vec<u8> = jump.iter().take(4).map(|m| m.1[0]).collect();
                assert_eq!(kinds, [0xFC, 0xF0, 0xF2, 0xFB]);
                assert_eq!(jump[2].1, [0xF2, 3, 0]);
                assert_eq!(s.step(Snapshot { playing: false, time: 0.6 }).iter().map(|m| m.1.clone()).collect::<Vec<_>>(), [vec![0xFC]]);
                assert!(s.step(Snapshot { playing: false, time: 0.6 }).is_empty());
            }
        }
        // MTC alone sends no clock messages, and nothing on stop.
        let mut s = Scheduler::new(Some(MtcRate::Fps25), false, 120.0);
        s.step(Snapshot { playing: true, time: 0.0 });
        assert!(s.step(Snapshot { playing: false, time: 0.1 }).is_empty());
    }

    /// Past the Song Position Pointer's 14 bits (about 34 minutes at 120 bpm, so any start under a one-hour ruler
    /// offset) the clock starts where playback is: no burst of the clocks between the clamped SPP and there.
    #[test]
    fn clock_start_past_the_song_position_range_sends_no_burst() {
        for t in [2047.0, 3600.0, 36_000.0] {
            let mut s = Scheduler::new(None, true, 120.0);
            let out = s.step(Snapshot { playing: true, time: t });
            let clocks = out.iter().filter(|m| m.1 == [0xF8]).count();
            assert!(clocks <= 6, "{t} s: {clocks} clocks at the start (a sixteenth at most)");
            assert!(out.iter().all(|m| m.0 >= t - 0.125 - 1e-9), "{t} s: nothing from before a sixteenth back");
            // Playback goes on at 48 clocks a second.
            let on = s.step(Snapshot { playing: true, time: t + 0.1 });
            assert_eq!(on.iter().filter(|m| m.1 == [0xF8]).count(), 5, "{t} s");
        }
    }

    #[test]
    fn song_position_and_clock_text() {
        assert_eq!(song_position(0.0, 120.0), 0);
        assert_eq!(song_position(2.0, 120.0), 16, "4 beats = 16 sixteenths");
        assert_eq!(song_position_seconds(16, 120.0), 2.0);
        assert_eq!(clock_text(0.0, 120.0, 4), "1.1.00");
        assert_eq!(clock_text(2.0 + 0.25, 120.0, 4), "2.1.12");
        let p = MidiPrefs::default();
        assert_eq!(serde_json::from_str::<MidiPrefs>("{}").unwrap(), p);
        assert_eq!((p.mtc_rate, p.freewheel_frames, p.generate_mtc), (MtcRate::Fps30, 10, false));
    }
}
