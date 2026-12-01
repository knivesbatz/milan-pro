// Export EDL (Milan Pro example script, Tools > Scripting)
// Writes the timeline as a CMX 3600 EDL named after the project, beside it (File > Export > EDL asks where).
if project.path == "" {
    throw "Save the project first: the EDL is written beside it.";
}
let file = project.name + ".edl";
let notes = export_edl(file);
message(`Wrote ${file} beside the project.`);
for note in notes {
    message(note);
}
