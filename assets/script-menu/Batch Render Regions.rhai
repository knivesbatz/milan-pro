// Batch Render Regions (Milan Pro example script, Tools > Scripting)
// Queues a render of each region of the project with the template below, to files named after the project and
// numbered by region, beside it (Tools > Scripting > Batch Render does this for any templates, with a dialog).
// render_templates() lists the template names.
const TEMPLATE = "MP4 H.264 (AAC)";

if project.path == "" {
    throw "Save the project first: the renders go beside it.";
}
if project.regions().is_empty() {
    throw "The project has no regions (Insert > Region, R).";
}
let files = batch_render([TEMPLATE], project.name + "_", "regions");
print(`${files.len()} renders queued`);
