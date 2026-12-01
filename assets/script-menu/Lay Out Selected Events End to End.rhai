// Lay Out Selected Events End to End (Milan Pro example script, Tools > Scripting)
// On each track, the selected events move to follow one another from where the first of them starts, GAP seconds
// apart (0: no gap). Events that are not selected stay where they are.
const GAP = 0.0;

let selected = project.selected_events();
if selected.len() < 2 {
    throw "Select two or more events on a track first.";
}
let moved = 0;
for t in project.tracks() {
    let mine = selected.filter(|e| e.track == t);
    if mine.len() < 2 {
        continue;
    }
    mine.sort(|a, b| if a.start < b.start { -1 } else if a.start > b.start { 1 } else { 0 });
    let at = mine[0].end + GAP;
    for i in 1..mine.len() {
        let e = mine[i];
        if e.start != at {
            e.start = at;
            moved += 1;
        }
        at = e.end + GAP;
    }
}
print(`${moved} events moved`);
