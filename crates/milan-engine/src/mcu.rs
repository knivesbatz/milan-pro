//! R59: External Control. A Mackie Control Universal (MCU) surface over MIDI (Options › External Control, Preferences
//! › External Control & Automation): the transport buttons (Play, Stop, Record, Rewind, Fast Forward and Cycle for
//! Loop Playback), the jog wheel moving the cursor (a frame a click, a second with Scrub lit), eight channel strips on
//! a bank of the tracks (fader: volume, or a video track's level; V-Pot: pan, pushed: centre; Mute, Solo, Select),
//! Bank and Channel ◄ ► moving the bank, the master fader, and back to the surface the motor faders, the button lamps,
//! the V-Pot rings, the scribble strips (track names over pan or level) and the timecode display.
//!
//! The MCU messages (pitch bend faders, note on/off buttons and lamps, relative CC V-Pots and jog wheel, CC rings and
//! timecode digits, SysEx LCD) are encoded and decoded by pure functions, and `Mcu` turns what the surface sends into
//! `Action`s and what the app shows into the messages that changed; all of it is tested without a device. Ports are
//! opened through `midir` only by `Link::open`, which the app calls only with devices on (never headless, in tests or
//! in the screenshot harness), as R59's MIDI timecode ports are.
use std::sync::{Arc, Mutex};
use serde::{Deserialize, Serialize};

/// Channel strips on a Mackie Control (an Extender adds eight more; Milan Pro drives the main unit).
pub const STRIPS: usize = 8;
/// The master fader's pitch bend channel.
pub const MASTER: u8 = 8;
/// Pan change of one V-Pot click (50 clicks from the centre to a side).
pub const PAN_STEP: f32 = 0.02;

/// The MCU note numbers of the buttons and lamps Milan Pro uses (a strip's button is its row's first note + strip).
pub mod note {
    pub const REC: u8 = 0x00;
    pub const SOLO: u8 = 0x08;
    pub const MUTE: u8 = 0x10;
    pub const SELECT: u8 = 0x18;
    pub const VPOT_PUSH: u8 = 0x20;
    pub const BANK_LEFT: u8 = 0x2E;
    pub const BANK_RIGHT: u8 = 0x2F;
    pub const CHANNEL_LEFT: u8 = 0x30;
    pub const CHANNEL_RIGHT: u8 = 0x31;
    pub const CYCLE: u8 = 0x56;
    pub const REWIND: u8 = 0x5B;
    pub const FAST_FWD: u8 = 0x5C;
    pub const STOP: u8 = 0x5D;
    pub const PLAY: u8 = 0x5E;
    pub const RECORD: u8 = 0x5F;
    pub const SCRUB: u8 = 0x65;
    /// Fader touch sensors: strip 1-8, then the master (0x70).
    pub const FADER_TOUCH: u8 = 0x68;
    /// The SMPTE / Beats lamps beside the timecode display.
    pub const SMPTE: u8 = 0x71;
    pub const BEATS: u8 = 0x72;
}

// ---- Messages ----

/// One message from the surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum McuIn {
    /// Button `note` pressed (true) or released.
    Button(u8, bool),
    /// Fader `strip` (`MASTER` = the master fader) moved to `pos`, 0 at the bottom to 1 at the top.
    Fader(u8, f32),
    /// V-Pot `strip` turned this many clicks (negative: counter-clockwise).
    VPot(u8, i8),
    /// The jog wheel turned this many clicks.
    Jog(i8),
}

/// MCU's relative encoding (V-Pots, jog wheel): bit 6 the direction (set: counter-clockwise), bits 0-5 the clicks.
fn relative(v: u8) -> i8 {
    let n = (v & 0x3F) as i8;
    if v & 0x40 != 0 { -n } else { n }
}

/// What the surface sent, or None for a message Milan Pro does not use (SysEx replies, other controllers).
pub fn decode(msg: &[u8]) -> Option<McuIn> {
    let (&status, data) = msg.split_first()?;
    match (status & 0xF0, status & 0x0F, data) {
        (0x90, 0, &[n, v, ..]) => Some(McuIn::Button(n, v > 0)),
        (0x80, 0, &[n, ..]) => Some(McuIn::Button(n, false)),
        (0xE0, ch, &[lsb, msb, ..]) if ch <= MASTER => Some(McuIn::Fader(ch, ((msb as u16) << 7 | lsb as u16) as f32 / 16383.0)),
        (0xB0, 0, &[c @ 0x10..=0x17, v, ..]) => Some(McuIn::VPot(c - 0x10, relative(v))),
        (0xB0, 0, &[0x3C, v, ..]) => Some(McuIn::Jog(relative(v))),
        _ => None,
    }
}

/// The 14-bit value of fader position `pos` (0-1).
pub fn fader_value(pos: f32) -> u16 {
    (pos.clamp(0.0, 1.0) * 16383.0).round() as u16
}

/// Move motor fader `strip` (`MASTER`: the master) to `pos`.
pub fn fader(strip: u8, pos: f32) -> [u8; 3] {
    let v = fader_value(pos);
    [0xE0 | (strip & 0x0F), (v & 0x7F) as u8, (v >> 7) as u8]
}

/// Lamp of button `note` on or off.
pub fn lamp(note: u8, on: bool) -> [u8; 3] {
    [0x90, note & 0x7F, if on { 0x7F } else { 0 }]
}

/// V-Pot `strip`'s LED ring: single-dot mode at `pos` 1-11 (6 the centre), 0 all off.
pub fn ring(strip: u8, pos: u8) -> [u8; 3] {
    [0xB0, 0x30 + (strip & 7), pos.min(11)]
}

/// The ring position of pan `pan` (-1 left, 1 right), or 0 (dark) for a strip without pan.
pub fn pan_ring(pan: Option<f32>) -> u8 {
    pan.map_or(0, |p| ((p.clamp(-1.0, 1.0) + 1.0) * 5.0).round() as u8 + 1)
}

/// Text on the LCD from character `offset` (0-55 the top row, 56-111 the bottom): MCU's SysEx, ASCII (anything else
/// shows as '?').
pub fn lcd(offset: u8, text: &str) -> Vec<u8> {
    let mut m = vec![0xF0, 0x00, 0x00, 0x66, 0x14, 0x12, offset.min(111)];
    m.extend(text.chars().map(|c| if (' '..='~').contains(&c) { c as u8 } else { b'?' }));
    m.push(0xF7);
    m
}

/// A character of the timecode display's seven-segment code (`c & 0x3F` of its ASCII: digits as they are, letters
/// from 1), with its dot.
pub fn seg_char(c: char, dot: bool) -> u8 {
    let c = if c.is_ascii() { c.to_ascii_uppercase() as u8 } else { b' ' };
    (c & 0x3F) | if dot { 0x40 } else { 0 }
}

/// Digit `i` of the timecode display (0 the leftmost of ten).
pub fn digit(i: usize, code: u8) -> [u8; 3] {
    [0xB0, 0x40 + (9 - i.min(9)) as u8, code & 0x7F]
}

/// The ten timecode digits of time `t` (seconds) at `fps`: hours in three digits, minutes, seconds, frames in three,
/// with the dots between them.
pub fn timecode_cells(t: f64, fps: f64) -> [u8; 10] {
    let fps = if fps > 0.0 { fps } else { 30.0 };
    let base = fps.round().max(1.0) as u64;
    let frames = (t.max(0.0) * fps + 1e-6).floor() as u64;
    let (f, secs) = (frames % base, frames / base);
    let text = format!("{:>3}{:02}{:02}{:>3}", (secs / 3600).min(999), secs / 60 % 60, secs % 60, f);
    let mut out = [0u8; 10];
    for (i, c) in text.chars().enumerate().take(10) {
        out[i] = seg_char(c, matches!(i, 2 | 4 | 6));
    }
    out
}

/// A strip's six characters and a space: `text` cut or padded.
pub fn cell(text: &str) -> String {
    let s: String = text.chars().take(6).collect();
    format!("{s:<6} ")
}

// ---- The surface ----

/// What one channel strip shows: a track.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StripView {
    /// The scribble strip's top row.
    pub name: String,
    /// Its bottom row (pan, or a video track's level).
    pub value: String,
    /// Fader position, 0-1.
    pub fader: f32,
    /// Pan, -1 to 1; None for a video track.
    pub pan: Option<f32>,
    pub mute: bool,
    pub solo: bool,
    pub select: bool,
}

/// What the app shows the surface: every track in track list order, the master fader and the transport.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SurfaceView {
    pub tracks: Vec<StripView>,
    pub master: f32,
    pub playing: bool,
    pub recording: bool,
    pub looping: bool,
    /// The timeline position (ruler time, seconds) and the project's frame rate.
    pub time: f64,
    pub fps: f64,
}

/// What the surface asks the app to do. Tracks are indexes into `SurfaceView::tracks`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Play,
    Stop,
    Record,
    Rewind,
    FastForward,
    Loop,
    /// The jog wheel: move the cursor `clicks` frames, or seconds with Scrub lit.
    Jog {
        clicks: i32,
        seconds: bool,
    },
    Fader {
        track: usize,
        pos: f32,
    },
    Master(f32),
    Pan {
        track: usize,
        delta: f32,
    },
    PanCenter(usize),
    Mute(usize),
    Solo(usize),
    Select(usize),
    /// A fader was let go: its move is over (the next one is another undo step).
    Release,
}

/// What was last sent, so only changes go out (None: unknown, sent on the next feedback).
#[derive(Clone, Debug, Default)]
struct Sent {
    faders: [Option<u16>; 9],
    lamps: Vec<Option<bool>>,
    rings: [Option<u8>; STRIPS],
    lcd: Vec<Option<String>>,
    digits: [Option<u8>; 10],
}

/// A Mackie Control's state on the app's side: the bank, the touched faders, Scrub, and what the surface shows.
#[derive(Clone, Debug, Default)]
pub struct Mcu {
    /// The track on strip 1.
    pub bank: usize,
    pub scrub: bool,
    touched: [bool; 9],
    sent: Sent,
}

/// The lamps the feedback drives.
const LAMPS: [u8; 6] = [note::PLAY, note::STOP, note::RECORD, note::CYCLE, note::SCRUB, note::SMPTE];

impl Mcu {
    /// Forget what the surface shows (it was just connected): the next feedback sends all of it.
    pub fn reset(&mut self) {
        self.sent = Sent::default();
        self.touched = [false; 9];
    }

    /// The track on `strip`, if the bank has one there.
    fn track(&self, strip: u8, tracks: usize) -> Option<usize> {
        Some(self.bank + strip as usize).filter(|&t| (strip as usize) < STRIPS && t < tracks)
    }

    /// Move the bank by `by` tracks (Bank: eight, Channel: one); strip 1 always shows a track.
    fn shift(&mut self, by: isize, tracks: usize) {
        let to = self.bank as isize + by;
        if by < 0 {
            self.bank = to.max(0) as usize;
        } else if (to as usize) < tracks {
            self.bank = to as usize;
        }
    }

    /// A message from the surface, with `tracks` tracks in the project: what the app should do, if anything. The
    /// bank, channel, Scrub and touch buttons are handled here.
    pub fn input(&mut self, m: McuIn, tracks: usize) -> Option<Action> {
        use note::*;
        match m {
            McuIn::Button(n, true) => match n {
                PLAY => Some(Action::Play),
                STOP => Some(Action::Stop),
                RECORD => Some(Action::Record),
                REWIND => Some(Action::Rewind),
                FAST_FWD => Some(Action::FastForward),
                CYCLE => Some(Action::Loop),
                SCRUB => {
                    self.scrub = !self.scrub;
                    None
                }
                BANK_LEFT | BANK_RIGHT | CHANNEL_LEFT | CHANNEL_RIGHT => {
                    let by = if matches!(n, BANK_LEFT | BANK_RIGHT) { STRIPS as isize } else { 1 };
                    self.shift(if matches!(n, BANK_LEFT | CHANNEL_LEFT) { -by } else { by }, tracks);
                    None
                }
                _ if (MUTE..MUTE + 8).contains(&n) => self.track(n - MUTE, tracks).map(Action::Mute),
                _ if (SOLO..SOLO + 8).contains(&n) => self.track(n - SOLO, tracks).map(Action::Solo),
                _ if (SELECT..SELECT + 8).contains(&n) => self.track(n - SELECT, tracks).map(Action::Select),
                _ if (VPOT_PUSH..VPOT_PUSH + 8).contains(&n) => self.track(n - VPOT_PUSH, tracks).map(Action::PanCenter),
                _ if (FADER_TOUCH..=FADER_TOUCH + 8).contains(&n) => {
                    self.touched[(n - FADER_TOUCH) as usize] = true;
                    None
                }
                _ => None,
            },
            McuIn::Button(n, false) if (note::FADER_TOUCH..=note::FADER_TOUCH + 8).contains(&n) => {
                let k = (n - note::FADER_TOUCH) as usize;
                // Let go: the motor may move it again (to where the app has it, sent anew).
                self.touched[k] = false;
                self.sent.faders[k] = None;
                Some(Action::Release)
            }
            McuIn::Button(..) => None,
            McuIn::Fader(s, pos) => {
                // The surface is where it was moved to: no motor move back to it.
                if let Some(f) = self.sent.faders.get_mut(s as usize) {
                    *f = Some(fader_value(pos));
                }
                if s == MASTER { Some(Action::Master(pos)) } else { self.track(s, tracks).map(|track| Action::Fader { track, pos }) }
            }
            McuIn::VPot(s, d) => self.track(s, tracks).map(|track| Action::Pan { track, delta: d as f32 * PAN_STEP }),
            McuIn::Jog(d) => (d != 0).then_some(Action::Jog { clicks: d as i32, seconds: self.scrub }),
        }
    }

    /// The messages that bring the surface to `v`: only what changed since the last call (everything after `reset`).
    /// A touched fader is not moved.
    pub fn feedback(&mut self, v: &SurfaceView) -> Vec<Vec<u8>> {
        let mut out: Vec<Vec<u8>> = Vec::new();
        self.bank = self.bank.min(v.tracks.len().saturating_sub(1));
        let sent = &mut self.sent;
        sent.lamps.resize(128, None);
        sent.lcd.resize(2 * STRIPS, None);
        let mut lamp_to = |n: u8, on: bool, out: &mut Vec<Vec<u8>>| {
            if sent.lamps[n as usize] != Some(on) {
                sent.lamps[n as usize] = Some(on);
                out.push(lamp(n, on).to_vec());
            }
        };
        for s in 0..STRIPS {
            let t = v.tracks.get(self.bank + s);
            let k = s as u8;
            lamp_to(note::MUTE + k, t.is_some_and(|t| t.mute), &mut out);
            lamp_to(note::SOLO + k, t.is_some_and(|t| t.solo), &mut out);
            lamp_to(note::SELECT + k, t.is_some_and(|t| t.select), &mut out);
        }
        let transport = [v.playing, !v.playing && !v.recording, v.recording, v.looping, self.scrub, true];
        for (n, on) in LAMPS.into_iter().zip(transport) {
            lamp_to(n, on, &mut out);
        }
        for s in 0..=STRIPS {
            let pos = if s == STRIPS { Some(v.master) } else { v.tracks.get(self.bank + s).map(|t| t.fader) };
            let val = fader_value(pos.unwrap_or(0.0));
            if !self.touched[s] && sent.faders[s] != Some(val) {
                sent.faders[s] = Some(val);
                out.push(fader(s as u8, pos.unwrap_or(0.0)).to_vec());
            }
        }
        for s in 0..STRIPS {
            let t = v.tracks.get(self.bank + s);
            let pos = t.map_or(0, |t| pan_ring(t.pan));
            if sent.rings[s] != Some(pos) {
                sent.rings[s] = Some(pos);
                out.push(ring(s as u8, pos).to_vec());
            }
            for (row, text) in [t.map_or("", |t| t.name.as_str()), t.map_or("", |t| t.value.as_str())].into_iter().enumerate() {
                let c = cell(text);
                if sent.lcd[row * STRIPS + s].as_ref() != Some(&c) {
                    out.push(lcd((row * 56 + s * 7) as u8, &c));
                    sent.lcd[row * STRIPS + s] = Some(c);
                }
            }
        }
        for (i, code) in timecode_cells(v.time, v.fps).into_iter().enumerate() {
            if sent.digits[i] != Some(code) {
                sent.digits[i] = Some(code);
                out.push(digit(i, code).to_vec());
            }
        }
        out
    }
}

/// What the surface is left showing when Milan Pro lets it go: faders down, lamps and rings off, the LCD and the
/// timecode display blank.
pub fn goodbye() -> Vec<Vec<u8>> {
    let mut out: Vec<Vec<u8>> = (0..=MASTER).map(|s| fader(s, 0.0).to_vec()).collect();
    let strips = (0..STRIPS as u8).flat_map(|k| [note::MUTE + k, note::SOLO + k, note::SELECT + k, note::REC + k]);
    out.extend(strips.chain(LAMPS).map(|n| lamp(n, false).to_vec()));
    out.extend((0..STRIPS as u8).map(|s| ring(s, 0).to_vec()));
    out.push(lcd(0, &" ".repeat(112)));
    out.extend((0..10).map(|i| digit(i, seg_char(' ', false)).to_vec()));
    out
}

// ---- Preferences ----

/// Preferences › External Control & Automation: the device type.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Device {
    #[default]
    None,
    MackieControl,
}

impl Device {
    pub const ALL: [Device; 2] = [Device::None, Device::MackieControl];

    pub fn name(self) -> &'static str {
        match self {
            Device::None => "(None)",
            Device::MackieControl => "Mackie Control",
        }
    }
}

/// Preferences › External Control & Automation and Options › External Control.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ControlPrefs {
    pub device: Device,
    /// The MIDI ports the surface is on (the MIDI page's port names).
    pub input: Option<String>,
    pub output: Option<String>,
    /// Options › External Control.
    pub enabled: bool,
}

impl ControlPrefs {
    /// The (input, output) ports to open, when on with a device and both ports chosen; else why not.
    pub fn ports(&self) -> Result<(String, String), &'static str> {
        if self.device == Device::None {
            return Err("choose a device in Options › Preferences › External Control & Automation first");
        }
        match (&self.input, &self.output) {
            (Some(i), Some(o)) => Ok((i.clone(), o.clone())),
            _ => Err("choose its MIDI input and output ports in Options › Preferences › External Control & Automation first"),
        }
    }
}

// ---- Ports ----

/// A Mackie Control's two MIDI ports, open: what it sends is queued for the app (`take`), which sends it messages.
/// Dropping it leaves the surface blank (`goodbye`).
pub struct Link {
    _input: midir::MidiInputConnection<()>,
    output: midir::MidiOutputConnection,
    queue: Arc<Mutex<Vec<Vec<u8>>>>,
}

impl Link {
    /// Open input port `input` and output port `output`; what arrives wakes the app through `wake`.
    pub fn open(input: &str, output: &str, wake: crate::Repaint) -> Result<Self, String> {
        let mut i = midir::MidiInput::new(crate::midi::CLIENT).map_err(|e| format!("MIDI is not available: {e}"))?;
        i.ignore(midir::Ignore::ActiveSense);
        let port = i.ports().into_iter().find(|p| i.port_name(p).ok().as_deref() == Some(input));
        let port = port.ok_or_else(|| format!("The MIDI input port \"{input}\" is not there."))?;
        let queue: Arc<Mutex<Vec<Vec<u8>>>> = Arc::default();
        let q = queue.clone();
        let conn_in = i
            .connect(
                &port,
                "milan-control-in",
                move |_, msg, _| {
                    q.lock().unwrap().push(msg.to_vec());
                    wake.request_repaint();
                },
                (),
            )
            .map_err(|e| format!("Cannot open the MIDI input port \"{input}\": {e}"))?;
        let o = midir::MidiOutput::new(crate::midi::CLIENT).map_err(|e| format!("MIDI is not available: {e}"))?;
        let port = o.ports().into_iter().find(|p| o.port_name(p).ok().as_deref() == Some(output));
        let port = port.ok_or_else(|| format!("The MIDI output port \"{output}\" is not there."))?;
        let output = o.connect(&port, "milan-control-out").map_err(|e| format!("Cannot open the MIDI output port \"{output}\": {e}"))?;
        Ok(Link { _input: conn_in, output, queue })
    }

    /// What the surface sent since the last call.
    pub fn take(&self) -> Vec<Vec<u8>> {
        std::mem::take(&mut *self.queue.lock().unwrap())
    }

    pub fn send(&mut self, msgs: &[Vec<u8>]) {
        for m in msgs {
            let _ = self.output.send(m);
        }
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.send(&goodbye());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every incoming message kind decodes: buttons pressed and released (note on with velocity 0, note off), the
    /// 14-bit pitch bend faders and the master, relative V-Pots and the jog wheel; others are ignored.
    #[test]
    fn surface_messages_decode() {
        assert_eq!(decode(&[0x90, note::PLAY, 0x7F]), Some(McuIn::Button(note::PLAY, true)));
        assert_eq!(decode(&[0x90, note::PLAY, 0x00]), Some(McuIn::Button(note::PLAY, false)));
        assert_eq!(decode(&[0x80, 0x12, 0x40]), Some(McuIn::Button(0x12, false)));
        assert_eq!(decode(&[0xE3, 0x7F, 0x7F]), Some(McuIn::Fader(3, 1.0)));
        assert_eq!(decode(&[0xE8, 0x00, 0x00]), Some(McuIn::Fader(MASTER, 0.0)));
        let Some(McuIn::Fader(0, mid)) = decode(&[0xE0, 0x00, 0x40]) else { panic!() };
        assert!((mid - 8192.0 / 16383.0).abs() < 1e-6);
        assert_eq!(decode(&[0xB0, 0x12, 0x03]), Some(McuIn::VPot(2, 3)));
        assert_eq!(decode(&[0xB0, 0x17, 0x41]), Some(McuIn::VPot(7, -1)));
        assert_eq!(decode(&[0xB0, 0x3C, 0x01]), Some(McuIn::Jog(1)));
        assert_eq!(decode(&[0xB0, 0x3C, 0x45]), Some(McuIn::Jog(-5)));
        for other in [&[0xE9, 0, 0][..], &[0x91, 1, 1], &[0xB0, 0x20, 1], &[0xF0, 0, 0, 0x66, 0x14, 0x01, 0xF7], &[], &[0x90, 1]] {
            assert_eq!(decode(other), None, "{other:02X?}");
        }
    }

    /// The outgoing messages byte for byte: a motor fader (14 bits, LSB first) round-trips through the decoder,
    /// lamps, a pan ring, the LCD SysEx, the timecode digits right to left with their dots.
    #[test]
    fn feedback_messages_byte_for_byte() {
        assert_eq!(fader(2, 1.0), [0xE2, 0x7F, 0x7F]);
        assert_eq!(fader(MASTER, 0.0), [0xE8, 0, 0]);
        for pos in [0.0, 0.25, 0.7, 1.0] {
            let Some(McuIn::Fader(5, back)) = decode(&fader(5, pos)) else { panic!() };
            assert!((back - pos).abs() < 1.0 / 16383.0, "{pos}");
        }
        assert_eq!((lamp(note::MUTE + 1, true), lamp(note::PLAY, false)), ([0x90, 0x11, 0x7F], [0x90, 0x5E, 0x00]));
        assert_eq!((pan_ring(Some(-1.0)), pan_ring(Some(0.0)), pan_ring(Some(1.0)), pan_ring(None)), (1, 6, 11, 0));
        assert_eq!(ring(3, pan_ring(Some(0.5))), [0xB0, 0x33, 9]);
        assert_eq!(lcd(56, "Vox é"), [0xF0, 0x00, 0x00, 0x66, 0x14, 0x12, 56, b'V', b'o', b'x', b' ', b'?', 0xF7]);
        assert_eq!((seg_char('0', false), seg_char('9', true), seg_char('A', false), seg_char(' ', false)), (0x30, 0x79, 0x01, 0x20));
        assert_eq!(digit(0, 0x31), [0xB0, 0x49, 0x31]);
        assert_eq!(digit(9, 0x32), [0xB0, 0x40, 0x32]);
        // 01:02:03, frame 4 at 25 fps: "  1" "02" "03" "  4" with dots after the hours, minutes and seconds.
        let c = timecode_cells(3723.0 + 4.0 / 25.0, 25.0);
        let text: String = c.iter().map(|&b| (b & 0x3F) as char).collect();
        assert_eq!(text, "  10203  4");
        assert_eq!(c.iter().map(|&b| b & 0x40 != 0).collect::<Vec<_>>(), [false, false, true, false, true, false, true, false, false, false]);
        assert_eq!(cell("Dialogue"), "Dialog ");
        assert_eq!(cell("FX"), "FX     ");
    }

    fn view(n: usize) -> SurfaceView {
        let tracks = (0..n)
            .map(|k| StripView {
                name: format!("Trk {k}"),
                value: "C".into(),
                fader: 0.7,
                pan: (k > 0).then_some(0.0),
                mute: k == 1,
                ..Default::default()
            })
            .collect();
        SurfaceView { tracks, master: 0.7, fps: 30.0, ..Default::default() }
    }

    /// The buttons and controls map to actions on the bank's tracks; bank and channel shift stay within the tracks;
    /// strips past the last track do nothing; Scrub turns the jog wheel to seconds.
    #[test]
    fn input_maps_to_the_banked_tracks() {
        let mut m = Mcu::default();
        let b = |n| McuIn::Button(n, true);
        assert_eq!(m.input(b(note::PLAY), 3), Some(Action::Play));
        assert_eq!(m.input(b(note::CYCLE), 3), Some(Action::Loop));
        assert_eq!(m.input(b(note::REWIND), 3), Some(Action::Rewind));
        assert_eq!(m.input(McuIn::Button(note::PLAY, false), 3), None, "a release does nothing");
        assert_eq!(m.input(b(note::MUTE + 2), 3), Some(Action::Mute(2)));
        assert_eq!(m.input(b(note::SOLO + 3), 3), None, "no fourth track");
        assert_eq!(m.input(McuIn::Fader(1, 0.5), 3), Some(Action::Fader { track: 1, pos: 0.5 }));
        assert_eq!(m.input(McuIn::Fader(MASTER, 0.25), 3), Some(Action::Master(0.25)));
        assert_eq!(m.input(McuIn::VPot(0, -2), 3), Some(Action::Pan { track: 0, delta: -2.0 * PAN_STEP }));
        assert_eq!(m.input(b(note::VPOT_PUSH), 3), Some(Action::PanCenter(0)));
        assert_eq!(m.input(McuIn::Jog(3), 3), Some(Action::Jog { clicks: 3, seconds: false }));
        assert_eq!(m.input(b(note::SCRUB), 3), None);
        assert_eq!(m.input(McuIn::Jog(-1), 3), Some(Action::Jog { clicks: -1, seconds: true }));
        // 20 tracks: banks of eight, the last showing tracks 12-19; channel shift one at a time.
        m.input(b(note::BANK_RIGHT), 20);
        assert_eq!(m.bank, 8);
        assert_eq!(m.input(b(note::SELECT), 20), Some(Action::Select(8)));
        m.input(b(note::BANK_RIGHT), 20);
        m.input(b(note::BANK_RIGHT), 20);
        assert_eq!(m.bank, 16, "the last bank");
        assert_eq!(m.input(b(note::MUTE + 3), 20), Some(Action::Mute(19)));
        assert_eq!(m.input(b(note::MUTE + 4), 20), None);
        m.input(b(note::CHANNEL_LEFT), 20);
        assert_eq!(m.bank, 15);
        for _ in 0..4 {
            m.input(b(note::BANK_LEFT), 20);
        }
        assert_eq!(m.bank, 0);
        // Channel shift goes on while strip 1 has a track.
        m.input(b(note::CHANNEL_RIGHT), 3);
        m.input(b(note::CHANNEL_RIGHT), 3);
        m.input(b(note::CHANNEL_RIGHT), 3);
        assert_eq!((m.bank, m.input(b(note::MUTE), 3)), (2, Some(Action::Mute(2))));
    }

    /// Feedback sends everything once, then only changes; a touched fader is not moved until let go, and a fader the
    /// surface moved is not sent back; the bank moves the strips' names, lamps and faders.
    #[test]
    fn feedback_sends_only_changes() {
        let mut m = Mcu::default();
        let mut v = view(10);
        let first = m.feedback(&v);
        let lcds = first.iter().filter(|x| x[0] == 0xF0).count();
        let faders = first.iter().filter(|x| x[0] & 0xF0 == 0xE0).count();
        let digits = first.iter().filter(|x| x[0] == 0xB0 && x[1] >= 0x40).count();
        assert_eq!((lcds, faders, digits), (16, 9, 10));
        assert!(first.contains(&lcd(0, "Trk 0  ")) && first.contains(&lamp(note::MUTE + 1, true).to_vec()) && first.contains(&ring(0, 0).to_vec()));
        assert!(m.feedback(&v).is_empty(), "nothing changed");
        v.tracks[2].fader = 0.5;
        assert_eq!(m.feedback(&v), [fader(2, 0.5).to_vec()]);
        // Touched: the app's value does not move the motor; let go, it does.
        assert_eq!(m.input(McuIn::Button(note::FADER_TOUCH + 2, true), 10), None);
        v.tracks[2].fader = 0.3;
        assert!(m.feedback(&v).is_empty());
        assert_eq!(m.input(McuIn::Button(note::FADER_TOUCH + 2, false), 10), Some(Action::Release));
        assert_eq!(m.feedback(&v), [fader(2, 0.3).to_vec()]);
        // Moved on the surface to where the app then has it: nothing goes back.
        m.input(McuIn::Fader(4, 0.6), 10);
        v.tracks[4].fader = 0.6;
        assert!(m.feedback(&v).is_empty());
        // Playing: Play lit, Stop dark; the timecode's changed digits only.
        (v.playing, v.time) = (true, 1.0);
        let out = m.feedback(&v);
        assert!(out.contains(&lamp(note::PLAY, true).to_vec()) && out.contains(&lamp(note::STOP, false).to_vec()));
        assert_eq!(out.iter().filter(|x| x[0] == 0xB0).count(), 1, "{out:02X?}");
        // Bank right: strip 1 shows track 8, strips 3-8 go blank.
        m.input(McuIn::Button(note::BANK_RIGHT, true), 10);
        let out = m.feedback(&v);
        assert!(out.contains(&lcd(0, "Trk 8  ")) && out.contains(&lcd(14, "       ")) && out.contains(&fader(2, 0.0).to_vec()), "{out:02X?}");
        assert!(out.contains(&lamp(note::MUTE + 1, false).to_vec()));
        // After a reset everything goes again.
        m.reset();
        assert!(m.feedback(&v).len() > 40);
    }

    /// Letting the surface go puts every fader down and blanks the lamps, rings, LCD and timecode.
    #[test]
    fn goodbye_blanks_the_surface() {
        let g = goodbye();
        assert!(g.contains(&fader(MASTER, 0.0).to_vec()) && g.contains(&lamp(note::SOLO + 7, false).to_vec()));
        assert!(g.contains(&lcd(0, &" ".repeat(112))) && g.contains(&digit(9, 0x20).to_vec()) && g.contains(&ring(7, 0).to_vec()));
    }

    /// The preferences say why the surface cannot open until a device and both ports are chosen.
    #[test]
    fn prefs_need_a_device_and_ports() {
        let mut p = ControlPrefs::default();
        assert!(p.ports().unwrap_err().contains("choose a device"));
        p.device = Device::MackieControl;
        p.input = Some("MCU In".into());
        assert!(p.ports().unwrap_err().contains("ports"));
        p.output = Some("MCU Out".into());
        assert_eq!(p.ports(), Ok(("MCU In".into(), "MCU Out".into())));
        let back: ControlPrefs = serde_json::from_str("{}").unwrap();
        assert_eq!(back, ControlPrefs::default());
    }
}
