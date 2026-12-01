// Add Markers at Event Starts (Milan Pro example script, Tools > Scripting)
// A marker at the start of each selected event, named after the event; with no event selected, at the start of
// every event of the project. A time that already has a marker gets no second one.
let events = project.selected_events();
if events.is_empty() {
    events = project.events();
}
let taken = project.markers().map(|m| m.position);
let added = 0;
for e in events {
    if !taken.contains(e.start) {
        project.add_marker(e.start, e.name);
        taken.push(e.start);
        added += 1;
    }
}
print(`${added} markers added`);
