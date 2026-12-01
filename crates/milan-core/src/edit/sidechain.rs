//! Side-chain inputs: `AudioSettings::sidechains` maps the id of a VST3 or CLAP effect with an auxiliary input (on an
//! audio track, a bus or assignable FX chain, or the master) to the audio track or bus whose sound feeds that input.
//! The sound is taken after the source's FX and before its fader, as most DAWs tap a side-chain: the source's Volume,
//! Pan, Mute and their envelopes leave it alone. The mixer renders a source before the FX that listens to it, so the
//! routing (outputs, sends and side-chains together) must stay free of loops: `set_sidechain` refuses one, and the mix
//! plan cuts one that a later routing change made.
use std::collections::BTreeMap;
use super::*;

/// Where an audio FX chain is, for side-chain routing.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum AudioNode {
    Track(String),
    /// A bus or an assignable FX chain.
    Bus(String),
    Master,
}

/// The node whose chain holds FX `fx`: an audio track, a bus or assignable FX chain (input busses not: they are not
/// mixed), or the master; None for any other FX (event FX, media FX, video).
pub fn fx_node(tl: &Timeline, fx: &str) -> Option<AudioNode> {
    if let Some(t) = tl.audio_tracks.iter().find(|t| t.fx.iter().any(|f| f.id == fx)) {
        return Some(AudioNode::Track(t.id.clone()));
    }
    if let Some(b) = tl.audio.buses.iter().chain(&tl.audio.fx).find(|b| b.fx.iter().any(|f| f.id == fx)) {
        return Some(AudioNode::Bus(b.id.clone()));
    }
    tl.master.audio_fx.iter().any(|f| f.id == fx).then_some(AudioNode::Master)
}

/// The name a track or bus goes by in the side-chain list: "Track 2", "Track 2: Kick", "Bus A", "FX 1".
pub fn node_name(tl: &Timeline, id: &str) -> String {
    if let Some((i, t)) = tl.audio_tracks.iter().enumerate().find(|(_, t)| t.id == id) {
        return if t.name.trim().is_empty() { format!("Track {}", i + 1) } else { format!("Track {}: {}", i + 1, t.name.trim()) };
    }
    tl.audio.bus(id).map_or_else(|| "(missing)".to_string(), |b| b.name.clone())
}

/// What can feed a side-chain: every audio track, bus and assignable FX chain, as (id, name), in that order.
pub fn sidechain_sources(tl: &Timeline) -> Vec<(String, String)> {
    let tracks = tl.audio_tracks.iter().map(|t| t.id.clone());
    let buses = tl.audio.buses.iter().chain(&tl.audio.fx).map(|b| b.id.clone());
    tracks.chain(buses).map(|id| (id.clone(), node_name(tl, &id))).collect()
}

/// The tracks and busses `id`'s sound goes into directly: its output bus, its sends (a track), and the chains whose
/// side-chain it feeds by `sc`, but FX `skip`'s.
fn feeds(tl: &Timeline, sc: &BTreeMap<String, String>, id: &str, skip: Option<&str>) -> Vec<String> {
    let mut v = Vec::new();
    let out = |o: &Out| match o {
        Out::Bus(b) if tl.audio.buses.iter().any(|x| x.id == *b) => Some(b.clone()),
        _ => None,
    };
    if let Some(t) = tl.audio_tracks.iter().find(|t| t.id == id) {
        v.extend(out(&t.out));
        v.extend(t.sends.iter().filter(|s| tl.audio.bus(&s.to).is_some()).map(|s| s.to.clone()));
    } else if let Some(b) = tl.audio.buses.iter().chain(&tl.audio.fx).find(|b| b.id == id) {
        v.extend(out(&b.out));
    }
    for (fx, src) in sc {
        if src == id && Some(fx.as_str()) != skip {
            if let Some(AudioNode::Track(n) | AudioNode::Bus(n)) = fx_node(tl, fx) {
                v.push(n);
            }
        }
    }
    v
}

/// `from`'s sound reaches track or bus `to` through outputs, sends and side-chains (FX `skip`'s side-chain aside).
pub fn audio_reaches(tl: &Timeline, from: &str, to: &str, skip: Option<&str>) -> bool {
    reaches(tl, &tl.audio.sidechains, from, to, skip)
}

fn reaches(tl: &Timeline, sc: &BTreeMap<String, String>, from: &str, to: &str, skip: Option<&str>) -> bool {
    let mut seen: HashSet<String> = HashSet::new();
    let mut todo = vec![from.to_string()];
    while let Some(n) = todo.pop() {
        if n == to {
            return true;
        }
        if seen.insert(n.clone()) {
            todo.extend(feeds(tl, sc, &n, skip));
        }
    }
    false
}

/// Why track or bus `src` cannot feed the side-chain of FX `fx` (it is that FX's own track or bus, or that would make
/// a loop); None when it can.
pub fn sidechain_refused(tl: &Timeline, fx: &str, src: &str) -> Option<String> {
    refused(tl, &tl.audio.sidechains, fx, src)
}

fn refused(tl: &Timeline, sc: &BTreeMap<String, String>, fx: &str, src: &str) -> Option<String> {
    let Some(node) = fx_node(tl, fx) else {
        return Some("A side-chain input can be fed on track, bus and master FX only (not on event FX).".into());
    };
    if !tl.audio_tracks.iter().any(|t| t.id == src) && !tl.audio.buses.iter().chain(&tl.audio.fx).any(|b| b.id == src) {
        return Some("The side-chain source must be an audio track, a bus or an assignable FX chain.".into());
    }
    let (AudioNode::Track(owner) | AudioNode::Bus(owner)) = node else { return None }; // the master: everything comes before it
    let (s, o) = (node_name(tl, src), node_name(tl, &owner));
    if owner == src {
        return Some(format!("{s} cannot feed the side-chain of its own FX: the side-chain is taken after them."));
    }
    reaches(tl, sc, &owner, src, Some(fx)).then(|| {
        format!("{s} cannot feed a side-chain on {o}: {o} already feeds {s} (through its output, a send or a side-chain), so that would make a loop.")
    })
}

/// Side-chain: FX `fx`'s side-chain input fed by track or bus `src` (Some), or by nothing (None). Err with the reason
/// when it is refused (`sidechain_refused`); Ok(false) when nothing changed.
pub fn set_sidechain(project: &mut Project, fx: &str, src: Option<&str>) -> Result<bool, String> {
    let tl = &project.timeline;
    if let Some(src) = src {
        if let Some(why) = sidechain_refused(tl, fx, src) {
            return Err(why);
        }
    }
    let now = tl.audio.sidechains.get(fx).map(String::as_str);
    if now == src {
        return Ok(false);
    }
    let map = &mut project.timeline.audio.sidechains;
    match src {
        Some(s) => map.insert(fx.to_string(), s.to_string()),
        None => map.remove(fx),
    };
    Ok(changed(project, true))
}

/// The side-chains whose source and FX both still exist and make no loop, by FX id, in a deterministic order: what
/// the mix plays. A loop (only a later routing change, or a hand-edited project, makes one) is cut at the side-chain
/// that closes it, in FX id order.
pub fn live_sidechains(tl: &Timeline) -> Vec<(String, String)> {
    let mut kept = BTreeMap::new();
    for (fx, src) in &tl.audio.sidechains {
        if refused(tl, &kept, fx, src).is_none() {
            kept.insert(fx.clone(), src.clone());
        }
    }
    kept.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fx(id: &str) -> Fx {
        Fx { id: id.into(), plugin: "vst3:X".into(), enabled: true, ..crate::plugins::new_fx(crate::plugins::find("milan.afx.eq").unwrap(), None) }
    }

    fn project() -> Project {
        let mut p = Project::new("sc");
        p.timeline.add_audio_track();
        p.timeline.audio.buses.push(Bus::new("Bus A".into(), Vec::new()));
        let a = p.timeline.audio.buses[0].id.clone();
        let tl = &mut p.timeline;
        (tl.audio_tracks[0].fx, tl.audio_tracks[1].fx) = (vec![fx("f0")], vec![fx("f1")]);
        (tl.audio_tracks[0].name, tl.audio_tracks[1].name) = (String::new(), "Kick".into());
        tl.audio.buses[0].fx = vec![fx("fb")];
        tl.master.audio_fx = vec![fx("fm")];
        tl.audio_tracks[0].out = Out::Bus(a);
        p
    }

    /// A side-chain is set, changed and cleared; persisted with the project; its own track, a loop through an output
    /// and a loop through another side-chain are refused with a message; the master's can take anything.
    #[test]
    fn sidechains_route_without_loops() {
        let mut p = project();
        let tl = &p.timeline;
        let (t0, t1, a) = (tl.audio_tracks[0].id.clone(), tl.audio_tracks[1].id.clone(), tl.audio.buses[0].id.clone());
        assert_eq!(fx_node(tl, "f1"), Some(AudioNode::Track(t1.clone())));
        assert_eq!(fx_node(tl, "fb"), Some(AudioNode::Bus(a.clone())));
        assert_eq!((fx_node(tl, "fm"), fx_node(tl, "nope")), (Some(AudioNode::Master), None));
        assert_eq!(sidechain_sources(tl).iter().map(|s| s.1.as_str()).collect::<Vec<_>>(), ["Track 1", "Track 2: Kick", "Bus A"]);
        // Track 2 ducks Track 1: fine; again: nothing changes.
        assert_eq!(set_sidechain(&mut p, "f0", Some(&t1)), Ok(true));
        assert_eq!(set_sidechain(&mut p, "f0", Some(&t1)), Ok(false));
        // Its own track.
        assert!(set_sidechain(&mut p, "f1", Some(&t1)).unwrap_err().contains("its own FX"));
        // Track 1 goes into Bus A: Bus A cannot key Track 1's FX (Track 1 feeds Bus A).
        let e = set_sidechain(&mut p, "f0", Some(&a)).unwrap_err();
        assert!(e.contains("Track 1 already feeds Bus A") && e.contains("loop"), "{e}");
        // Track 1 now feeds Track 2's chain through its side-chain... and Track 2 already keys Track 1: a loop.
        let e = set_sidechain(&mut p, "f1", Some(&t0)).unwrap_err();
        assert!(e.contains("Track 2: Kick already feeds Track 1"), "{e}");
        // The master and a bus can be keyed from anything that is not downstream of them.
        assert_eq!(set_sidechain(&mut p, "fm", Some(&a)), Ok(true));
        // Bus A keyed by Track 1, which already goes into it: upstream, so no loop.
        assert_eq!(set_sidechain(&mut p, "fb", Some(&t0)), Ok(true));
        assert_eq!(set_sidechain(&mut p, "fb", Some(&t1)), Ok(true));
        // Saved and loaded.
        let back: Project = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(back.timeline.audio.sidechains, p.timeline.audio.sidechains);
        assert_eq!(live_sidechains(&p.timeline).len(), 3);
        // A hand-edited project with a loop (Track 1 keys Track 2, which keys Track 1): the plan cuts the side-chain
        // that closes it.
        p.timeline.audio.sidechains.insert("f1".into(), t0.clone());
        let live = live_sidechains(&p.timeline);
        assert_eq!(live.len(), 3, "{live:?}");
        assert!(!live.iter().any(|(f, _)| f == "f1"), "the side-chain closing the loop is cut");
        // Cleared.
        assert_eq!(set_sidechain(&mut p, "fm", None), Ok(true));
        assert!(!p.timeline.audio.sidechains.contains_key("fm"));
        // An old project without the map loads with none, and one without side-chains writes none.
        let fresh = Project::new("x");
        assert!(!serde_json::to_string(&fresh).unwrap().contains("sidechains"));
    }
}
