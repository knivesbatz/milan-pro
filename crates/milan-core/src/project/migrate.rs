//! R42: project file format migration. A file carries `format_version` (0 = written before versioning); `migrate`
//! runs the steps from that version up to `FORMAT_VERSION` on the JSON before it is deserialized, so each step sees
//! exactly what the build of its time wrote. A step is a pure `Value -> Value`, and each has a test below. A file from
//! a newer build is never migrated down: `Project::open` opens it read-only instead.
use serde_json::{Map, Value};
use super::FORMAT_VERSION;

/// The steps, in order: `STEPS[n]` takes a version-`n` file to version `n + 1`.
const STEPS: &[fn(Value) -> Value] = &[v0_to_v1, v1_to_v2];

/// Bring a version-`from` file up to `FORMAT_VERSION`. `from >= FORMAT_VERSION` only stamps the version.
pub fn migrate(mut value: Value, from: u32) -> Value {
    for step in STEPS.iter().skip(from as usize).take(FORMAT_VERSION.saturating_sub(from) as usize) {
        value = step(value);
    }
    if let Value::Object(o) = &mut value {
        o.insert("format_version".into(), Value::from(FORMAT_VERSION));
    }
    value
}

/// 0 → 1: the first versioned format. Builds up to 0.7.0 wrote every optional field, `null` included (`loop_region`,
/// `rel_path`, `group`, `transition`, ...); the versioned format leaves an absent optional out, as later builds write
/// it, so the nulls go. Data is unchanged: every field the old builds wrote reads the same way in version 1.
fn v0_to_v1(mut value: Value) -> Value {
    fn strip_nulls(v: &mut Value) {
        match v {
            Value::Object(o) => {
                o.retain(|_, v| !v.is_null());
                o.values_mut().for_each(strip_nulls);
            }
            Value::Array(a) => a.iter_mut().for_each(strip_nulls),
            _ => {}
        }
    }
    if let Value::Object(o) = &mut value {
        for key in ["timeline", "media_pool"] {
            if let Some(v) = o.get_mut(key) {
                strip_nulls(v);
            }
        }
        // `Keyframes` maps and FX parameter maps keep their shape; only project-level optionals were stripped above.
        let _: &Map<String, Value> = o;
    }
    value
}

/// 1 → 2: Milan Pro's own VHS effect, VHS (Classic) (`milan.fx.vhs`), is gone; every event, track, media and Video
/// Output FX of it becomes the bundled VHS plug-in (`ofx:org.milanpro.vhs@1`) with its values mapped to the plug-in's
/// nearest parameters, enabled state and keyframes kept (`plugins::mvfx::upgrade_old_vhs`).
fn v1_to_v2(mut value: Value) -> Value {
    crate::plugins::mvfx::upgrade_old_vhs(&mut value);
    value
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn steps_cover_every_version() {
        assert_eq!(STEPS.len() as u32, FORMAT_VERSION, "one step per version bump");
    }

    #[test]
    fn v0_to_v1_strips_nulls_and_stamps_the_version() {
        use crate::project::{Clip, MediaItem, Project};
        // What a 0.7.0 build wrote: no format_version, and every optional field present, null when unset.
        let mut p = Project::new("Show");
        p.media_pool.push(MediaItem { id: "m".into(), path: "C:/a.mp4".into(), name: "a".into(), duration: 1.0, ..Default::default() });
        p.timeline.video_tracks[0].clips.push(Clip::new("c", 1.0, 2.0));
        let mut v0 = serde_json::to_value(&p).unwrap();
        v0.as_object_mut().unwrap().remove("format_version");
        v0["timeline"]["loop_region"] = Value::Null;
        v0["timeline"]["video_tracks"][0]["clips"][0]["group"] = Value::Null;
        v0["media_pool"][0]["rel_path"] = Value::Null;
        assert!(v0.get("format_version").is_none());
        let v1 = migrate(v0, 0);
        assert_eq!(v1["format_version"], json!(FORMAT_VERSION));
        assert!(v1["timeline"].get("loop_region").is_none());
        assert!(v1["timeline"]["video_tracks"][0]["clips"][0].get("group").is_none());
        assert!(v1["media_pool"][0].get("rel_path").is_none());
        assert_eq!(v1["media_pool"][0]["path"], json!("C:/a.mp4"));
        assert_eq!(v1["timeline"]["video_tracks"][0]["clips"][0]["position"], json!(1.0));
        // The migrated file deserializes as a project with the same content.
        let back: Project = serde_json::from_value(v1).unwrap();
        assert_eq!((back.format_version, back.name.as_str()), (FORMAT_VERSION, "Show"));
        assert_eq!(back.timeline.video_tracks[0].clips, p.timeline.video_tracks[0].clips);
    }

    /// VHS (Classic) as an event, track and Video Output FX of a version-1 file becomes the VHS plug-in, its values
    /// mapped (keyframe times and curves kept, a value never written at its old default), its id and enabled state
    /// kept; the file then reads as a project.
    #[test]
    fn v1_to_v2_turns_vhs_classic_into_the_plugin() {
        use crate::plugins::mvfx::VHS_PLUGIN;
        use crate::project::{Clip, Project};
        let mut p = Project::new("Show");
        p.timeline.video_tracks[0].clips.push(Clip::new("c", 0.0, 4.0));
        let mut v1 = serde_json::to_value(&p).unwrap();
        v1["format_version"] = json!(1);
        let key = |t: f64, v: f64, curve: &str| json!({"t": t, "v": v, "curve": curve});
        v1["timeline"]["video_tracks"][0]["clips"][0]["fx"] = json!([{
            "id": "event-vhs", "plugin": "milan.fx.vhs", "enabled": false,
            "params": {"bleed": {"keys": [key(0.0, 0.8, "Linear")]}, "noise": {"keys": [key(0.0, 0.1, "Smooth"), key(2.0, 0.5, "Hold")]},
                       "tracking": {"keys": [key(0.0, 0.0, "Linear")]}, "scanlines": {"keys": [key(0.0, 0.6, "Linear")]},
                       "stamp": {"keys": [key(0.0, 1.0, "Linear")]}, "seed": {"keys": [key(0.0, 7.0, "Linear")]}},
            "text": {"stamp_text": "JUN 14 2003"}
        }]);
        v1["timeline"]["video_tracks"][0]["fx"] = json!([{"id": "track-vhs", "plugin": "milan.fx.vhs", "enabled": true, "params": {}, "text": {}}]);
        v1["timeline"]["master"]["video_fx"] = json!([{"id": "out-vhs", "plugin": "milan.fx.vhs", "params": {"jitter": {"keys": []}}}]);
        let v2 = migrate(v1, 1);
        assert_eq!(v2["format_version"], json!(FORMAT_VERSION));
        let event = &v2["timeline"]["video_tracks"][0]["clips"][0]["fx"][0];
        assert_eq!((&event["id"], &event["plugin"], &event["enabled"]), (&json!("event-vhs"), &json!(VHS_PLUGIN), &json!(false)));
        let params = event["params"].as_object().unwrap();
        let mut keys: Vec<&str> = params.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["color_bleed_horiz", "seed", "stamp", "vhs_edge_wave", "vhs_head_switching", "video_chroma_noise", "video_noise"]);
        assert_eq!(params["color_bleed_horiz"], json!({"keys": [key(0.0, 5.0, "Linear")]}), "bleed 0.8");
        assert_eq!(params["video_noise"], json!({"keys": [key(0.0, 420.0, "Smooth"), key(2.0, 2100.0, "Hold")]}), "noise keyframes");
        assert_eq!(params["video_chroma_noise"], json!({"keys": [key(0.0, 819.0, "Smooth"), key(2.0, 4096.0, "Hold")]}));
        assert_eq!(params["vhs_head_switching"], json!({"keys": [key(0.0, 0.0, "Linear")]}), "no tracking noise");
        assert_eq!(params["vhs_edge_wave"], json!({"keys": [key(0.0, 2.0, "Linear")]}), "jitter at its old default 0.2");
        assert_eq!((&params["stamp"], &params["seed"]), (&json!({"keys": [key(0.0, 1.0, "Linear")]}), &json!({"keys": [key(0.0, 7.0, "Linear")]})));
        assert_eq!(event["text"], json!({"stamp_text": "JUN 14 2003"}));
        let defaults = |fx: &Value| {
            ["color_bleed_horiz", "vhs_head_switching", "vhs_edge_wave", "video_noise", "video_chroma_noise"]
                .map(|k| fx["params"][k]["keys"][0]["v"].as_f64().unwrap())
        };
        let track = &v2["timeline"]["video_tracks"][0]["fx"][0];
        assert_eq!((&track["id"], &track["plugin"]), (&json!("track-vhs"), &json!(VHS_PLUGIN)));
        assert_eq!(defaults(track), [3.0, 1.0, 2.0, 840.0, 1638.0], "VHS (Classic) at its defaults");
        let out = &v2["timeline"]["master"]["video_fx"][0];
        assert_eq!((&out["plugin"], defaults(out)), (&json!(VHS_PLUGIN), [3.0, 1.0, 2.0, 840.0, 1638.0]), "keyframes without keys");
        let back: Project = serde_json::from_value(v2).unwrap();
        assert_eq!(back.timeline.video_tracks[0].clips[0].fx[0].plugin, VHS_PLUGIN);
        assert!(!back.timeline.video_tracks[0].clips[0].fx[0].enabled && back.timeline.master.video_fx[0].enabled);
    }

    #[test]
    fn a_current_file_is_only_stamped() {
        let v = json!({"name": "x", "format_version": FORMAT_VERSION, "timeline": {"loop_region": null, "fx": [{"plugin": "milan.fx.vhs"}]}});
        let out = migrate(v, FORMAT_VERSION);
        assert_eq!(out["format_version"], json!(FORMAT_VERSION));
        assert!(out["timeline"]["loop_region"].is_null(), "no step ran on a current file");
        assert_eq!(out["timeline"]["fx"][0]["plugin"], json!("milan.fx.vhs"), "no step ran on a current file");
    }
}
