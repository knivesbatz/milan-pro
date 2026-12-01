//! OFX parametric (curve) parameters in the project. `Fx::text[name]` holds a parameter's curves as
//! `proto::curves_text` ("x:y;x:y|x:y;..." a curve per `|`); a parameter that animates holds its curves keyed as a whole,
//! one key per line, `@<FX time in seconds>=<curves>`. Between two keys whose curves have the same number of points each
//! point moves in a straight line; otherwise the earlier key holds until the next.
use super::proto::{Curves, curves_text, parse_curves};

/// One key: the curves at FX time `t` (seconds).
#[derive(Clone, Debug, PartialEq)]
pub struct Key {
    pub t: f64,
    pub curves: Curves,
}

/// The text holds keys (rather than one set of curves).
pub fn is_keyed(text: &str) -> bool {
    text.starts_with('@')
}

/// The keys of `text`, for `dim` curves, sorted by time: a plain text is one key at 0.
pub fn keys(text: &str, dim: usize) -> Vec<Key> {
    if !is_keyed(text) {
        return vec![Key { t: 0.0, curves: parse_curves(text, dim) }];
    }
    let mut v: Vec<Key> = text
        .lines()
        .filter_map(|l| {
            let (t, c) = l.strip_prefix('@')?.split_once('=')?;
            let t = t.trim().parse::<f64>().ok().filter(|t| t.is_finite())?;
            Some(Key { t, curves: parse_curves(c, dim) })
        })
        .collect();
    v.sort_by(|a, b| a.t.total_cmp(&b.t));
    v.dedup_by(|a, b| a.t == b.t);
    if v.is_empty() {
        v.push(Key { t: 0.0, curves: parse_curves("", dim) });
    }
    v
}

/// `keys` as the project stores them: one key at 0 is plain curves.
pub fn write(keys: &[Key]) -> String {
    match keys {
        [] => String::new(),
        [k] if k.t == 0.0 => curves_text(&k.curves),
        _ => keys.iter().map(|k| format!("@{}={}", k.t, curves_text(&k.curves))).collect::<Vec<_>>().join("\n"),
    }
}

/// The curves `text` gives at FX time `t`.
pub fn at(text: &str, dim: usize, t: f64) -> Curves {
    let k = keys(text, dim);
    let i = k.partition_point(|k| k.t <= t);
    if i == 0 {
        return k[0].curves.clone();
    }
    let (a, Some(b)) = (&k[i - 1], k.get(i)) else { return k[i - 1].curves.clone() };
    let same = a.curves.len() == b.curves.len() && a.curves.iter().zip(&b.curves).all(|(p, q)| p.len() == q.len());
    if !same {
        return a.curves.clone();
    }
    let f = ((t - a.t) / (b.t - a.t).max(1e-12)).clamp(0.0, 1.0);
    a.curves
        .iter()
        .zip(&b.curves)
        .map(|(p, q)| {
            let mut pts: Vec<[f64; 2]> = p.iter().zip(q).map(|(p, q)| [p[0] + (q[0] - p[0]) * f, p[1] + (q[1] - p[1]) * f]).collect();
            super::proto::sort_points(&mut pts);
            pts
        })
        .collect()
}

/// The key times of a keyed text (none for plain curves, which do not animate).
pub fn key_times(text: &str) -> Vec<f64> {
    if is_keyed(text) { keys(text, 1).into_iter().map(|k| k.t).collect() } else { Vec::new() }
}

/// More than one key: the curves change over time.
pub fn animates(text: &str) -> bool {
    key_times(text).len() > 1
}

/// `text` with `curves` set at FX time `t`: keyed (`keyed`) a key there (the key within half a frame of `t` replaced;
/// curves that were not keyed yet keep their old shape in a first key at 0, as a number's first key keeps its old
/// value), else the plain curves.
pub fn set_at(text: &str, dim: usize, t: f64, curves: Curves, fps: f64, keyed: bool) -> String {
    if !keyed {
        return curves_text(&curves);
    }
    let tol = 0.5 / fps.max(1.0);
    let mut k = keys(text, dim);
    match k.iter_mut().find(|k| (k.t - t).abs() < tol) {
        Some(key) => key.curves = curves,
        None => {
            k.push(Key { t, curves });
            k.sort_by(|a, b| a.t.total_cmp(&b.t));
        }
    }
    write(&k)
}

/// `text` without its keys within `tol` of `t` (at least one key stays).
pub fn delete_at(text: &str, dim: usize, t: f64, tol: f64) -> String {
    let mut k = keys(text, dim);
    let all = k.len();
    k.retain(|k| (k.t - t).abs() >= tol);
    if k.is_empty() || k.len() == all {
        return text.to_string();
    }
    write(&k)
}

/// `text` with its key within `tol` of `from` moved to `to`.
pub fn move_key(text: &str, dim: usize, from: f64, to: f64, tol: f64) -> String {
    let mut k = keys(text, dim);
    let Some(key) = k.iter_mut().find(|k| (k.t - from).abs() < tol) else { return text.to_string() };
    key.t = to.max(0.0);
    k.sort_by(|a, b| a.t.total_cmp(&b.t));
    write(&k)
}

/// Plain curves: the ones `text` gives at `t` (Animate turned off).
pub fn flatten(text: &str, dim: usize, t: f64) -> String {
    curves_text(&at(text, dim, t))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Plain curves are one key at 0 and write back as they were; keyed curves interpolate point by point between keys
    /// of the same shape and hold otherwise; keys are set (and replaced within half a frame), moved and deleted.
    #[test]
    fn whole_curve_keys() {
        let plain = "0:0;1:1|0:1;1:0";
        assert_eq!(keys(plain, 2), [Key { t: 0.0, curves: vec![vec![[0.0, 0.0], [1.0, 1.0]], vec![[0.0, 1.0], [1.0, 0.0]]] }]);
        assert_eq!(write(&keys(plain, 2)), plain);
        assert!(!is_keyed(plain) && key_times(plain).is_empty() && !animates(plain));
        // Keyed at 1 s with the second curve flattened: the first key keeps the old curves.
        let flat = vec![vec![[0.0, 0.0], [1.0, 1.0]], vec![[0.0, 0.5], [1.0, 0.5]]];
        let k = set_at(plain, 2, 1.0, flat.clone(), 30.0, true);
        assert_eq!(k, "@0=0:0;1:1|0:1;1:0\n@1=0:0;1:1|0:0.5;1:0.5");
        assert!(animates(&k));
        assert_eq!(key_times(&k), [0.0, 1.0]);
        assert_eq!(at(&k, 2, 0.5)[1], [[0.0, 0.75], [1.0, 0.25]], "halfway, point by point");
        assert_eq!(at(&k, 2, 3.0), flat, "after the last key it holds");
        // A key with another number of points holds until the next.
        let k3 = set_at(&k, 2, 2.0, vec![vec![[0.0, 0.0], [0.5, 0.9], [1.0, 1.0]], vec![]], 30.0, true);
        assert_eq!(at(&k3, 2, 1.5), flat);
        // Within half a frame of a key, that key is replaced.
        let k4 = set_at(&k3, 2, 2.01, vec![vec![[0.0, 0.25]], vec![]], 30.0, true);
        assert_eq!(key_times(&k4), [0.0, 1.0, 2.0]);
        assert_eq!(at(&k4, 2, 2.0)[0], [[0.0, 0.25]]);
        let moved = move_key(&k4, 2, 2.0, 3.0, 0.01);
        assert_eq!(key_times(&moved), [0.0, 1.0, 3.0]);
        let fewer = delete_at(&moved, 2, 1.0, 0.01);
        assert_eq!(key_times(&fewer), [0.0, 3.0]);
        assert_eq!(delete_at(plain, 2, 0.0, 0.01), plain, "the last key stays");
        assert_eq!(flatten(&k, 2, 0.5), "0:0;1:1|0:0.75;1:0.25");
        // Not keyed: plain curves.
        assert_eq!(set_at(&k, 2, 1.0, flat.clone(), 30.0, false), "0:0;1:1|0:0.5;1:0.5");
        // Keyed first away from 0, on a text with no curves yet: the old (empty) curves at 0, the new at the time.
        assert_eq!(set_at("", 1, 2.0, vec![vec![[0.0, 1.0]]], 30.0, true), "@0=\n@2=0:1");
    }
}
