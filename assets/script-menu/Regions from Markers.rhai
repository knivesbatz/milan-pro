// Regions from Markers (Milan Pro example script, Tools > Scripting)
// A region from each marker to the next one (the last marker's runs to the end of the project), named after the
// marker it starts at. Batch Render's Render Regions and Export Regions as Subtitles use regions.
let markers = project.markers();
if markers.is_empty() {
    throw "The project has no markers (Insert > Marker, M).";
}
let end = project.duration;
let added = 0;
for i in 0..markers.len() {
    let start = markers[i].position;
    let stop = if i + 1 < markers.len() { markers[i + 1].position } else { end };
    if stop > start {
        project.add_region(start, stop, markers[i].name);
        added += 1;
    }
}
print(`${added} regions added`);
