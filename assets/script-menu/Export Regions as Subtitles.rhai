// Export Regions as Subtitles (Milan Pro example script, Tools > Scripting)
// Each named region becomes a subtitle (its name the text) in a SubRip file named after the project, beside it.
// Change ".srt" to ".vtt" for WebVTT.
if project.path == "" {
    throw "Save the project first: the subtitles are written beside it.";
}
if project.regions().is_empty() {
    throw "The project has no regions: add some (Insert > Region, R) and name them.";
}
let file = project.name + ".srt";
let n = export_region_subtitles(file);
message(`${n} subtitles written to ${file}.`);
