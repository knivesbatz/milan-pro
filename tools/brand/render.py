"""Milan Pro brand: the splash still life, ray traced the way a 1993 desktop renderer drew it.

    blender -b --factory-startup --python tools/brand/render.py -- <out.png> <width> <height>

A blue film reel standing on a white-and-grey checkerboard with a yellow play wedge in front, a chrome ball and a
strip of film with aqua frames lying before it, under a navy-to-black backdrop. Rendered like the period's ray
tracers: every ray through the centre of its pixel (no anti-aliasing, so edges stay jagged), no denoising, point
lights with hard shadows, no bounced light, plastic with small sharp highlights and a perfect mirror ball and floor
coat. tools/brand/compose.py reduces it to 256 colours (an adaptive palette with error diffusion).
"""
import bpy
import bmesh
import math
import os
import sys
from mathutils import Vector

argv = sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else []
OUT = os.path.abspath(argv[0] if argv else "still1993.png")
W = int(argv[1]) if len(argv) > 1 else 400
H = int(argv[2]) if len(argv) > 2 else 400

bpy.ops.wm.read_factory_settings(use_empty=True)
sc = bpy.context.scene
sc.render.engine = "CYCLES"
sc.cycles.device = "CPU"
# One ray through the centre of each pixel, nothing smoothed: the jagged edges of a 1993 renderer.
sc.cycles.samples = 96
sc.cycles.use_denoising = False
sc.cycles.pixel_filter_type = "BOX"
# Ray tracer of the period: direct light and mirror reflections only.
sc.cycles.max_bounces = 4
sc.cycles.diffuse_bounces = 0
sc.cycles.glossy_bounces = 4
sc.cycles.transmission_bounces = 0
sc.render.resolution_x, sc.render.resolution_y = W, H
sc.render.resolution_percentage = 100
sc.cycles.filter_width = 0.01
sc.view_settings.view_transform = "Standard"
sc.render.image_settings.file_format = "PNG"
sc.render.image_settings.color_mode = "RGB"
sc.render.filepath = OUT


def lin(h):
    h = h.lstrip("#")
    c = [int(h[i:i + 2], 16) / 255.0 for i in (0, 2, 4)]
    return tuple([x / 12.92 if x <= 0.04045 else ((x + 0.055) / 1.055) ** 2.4 for x in c] + [1.0])


def principled(name, color, metallic=0.0, rough=0.25, spec=0.5):
    m = bpy.data.materials.new(name)
    m.use_nodes = True
    b = next(n for n in m.node_tree.nodes if n.type == "BSDF_PRINCIPLED")
    b.inputs["Base Color"].default_value = lin(color)
    b.inputs["Metallic"].default_value = metallic
    b.inputs["Roughness"].default_value = rough
    for k in ("Specular IOR Level", "Specular"):
        if k in b.inputs:
            b.inputs[k].default_value = spec
            break
    return m


def checker_material():
    m = bpy.data.materials.new("checker")
    m.use_nodes = True
    nt = m.node_tree
    b = next(n for n in nt.nodes if n.type == "BSDF_PRINCIPLED")
    ch = nt.nodes.new("ShaderNodeTexChecker")
    ch.inputs["Scale"].default_value = 44.0
    ch.inputs["Color1"].default_value = lin("#ffffff")
    ch.inputs["Color2"].default_value = lin("#808080")
    nt.links.new(ch.outputs["Color"], b.inputs["Base Color"])
    b.inputs["Roughness"].default_value = 0.0
    for k in ("Specular IOR Level", "Specular"):
        if k in b.inputs:
            b.inputs[k].default_value = 0.35
            break
    return m


BLUE = principled("reel", "#0000ff", rough=0.15, spec=0.8)
HUB = principled("hub", "#d8d8d8", metallic=1.0, rough=0.05)
FILM = principled("film", "#3a2412", rough=0.3)
YELLOW = principled("wedge", "#ffff00", rough=0.15, spec=0.8)
CHROME = principled("chrome", "#ffffff", metallic=1.0, rough=0.0)
STRIP = principled("strip", "#141414", rough=0.25)
FRAME = principled("frame", "#00ffff", rough=0.2)


def link(ob):
    sc.collection.objects.link(ob)
    return ob


def cylinder(name, r, depth, mat, segs=96):
    bm = bmesh.new()
    bmesh.ops.create_cone(bm, cap_ends=True, segments=segs, radius1=r, radius2=r, depth=depth)
    me = bpy.data.meshes.new(name)
    bm.to_mesh(me)
    ob = link(bpy.data.objects.new(name, me))
    ob.data.materials.append(mat)
    return ob


def cut(ob, cutter):
    mod = ob.modifiers.new("cut", "BOOLEAN")
    mod.operation = "DIFFERENCE"
    mod.object = cutter
    cutter.hide_render = True
    cutter.display_type = "WIRE"


def box(name, size, loc, mat, rot=(0, 0, 0)):
    bm = bmesh.new()
    bmesh.ops.create_cube(bm, size=1.0)
    me = bpy.data.meshes.new(name)
    bm.to_mesh(me)
    ob = link(bpy.data.objects.new(name, me))
    ob.scale = size
    ob.location = loc
    ob.rotation_euler = rot
    ob.data.materials.append(mat)
    return ob


# The reel stands on its rim: axis along Y (towards the camera, turned a little).
reel = link(bpy.data.objects.new("reel", None))
holes = []
for k in range(5):
    a = math.radians(90 + k * 72)
    c = cylinder("hole%d" % k, 0.26, 2.0, BLUE, 48)
    c.rotation_euler = (math.radians(90), 0, 0)
    c.location = (math.cos(a) * 0.58, 0, math.sin(a) * 0.58)
    c.parent = reel
    holes.append(c)
for side in (-1, 1):
    fl = cylinder("flange%d" % side, 1.0, 0.07, BLUE, 128)
    fl.rotation_euler = (math.radians(90), 0, 0)
    fl.location = (0, side * 0.2, 0)
    fl.parent = reel
    for h in holes:
        cut(fl, h)
pack = cylinder("pack", 0.8, 0.33, FILM, 96)
pack.rotation_euler = (math.radians(90), 0, 0)
pack.parent = reel
hub = cylinder("hub", 0.2, 0.56, HUB, 48)
hub.rotation_euler = (math.radians(90), 0, 0)
hub.parent = reel
reel.location = (0, 0, 1.0)
reel.rotation_euler = (0, 0, math.radians(-28))

# Yellow play wedge leaning on the floor in front of the reel, lower right.
bm = bmesh.new()
s = 0.55
vs = [bm.verts.new((s * math.cos(a), 0, s * math.sin(a))) for a in (0, 2 * math.pi / 3, 4 * math.pi / 3)]
f = bm.faces.new(vs)
ext = bmesh.ops.extrude_face_region(bm, geom=[f])
bmesh.ops.translate(bm, verts=[v for v in ext["geom"] if isinstance(v, bmesh.types.BMVert)], vec=(0, 0.18, 0))
bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
me = bpy.data.meshes.new("wedge")
bm.to_mesh(me)
wedge = link(bpy.data.objects.new("wedge", me))
wedge.data.materials.append(YELLOW)
wedge.location = (0.95, -1.05, 0.5)
wedge.rotation_euler = (0, 0, math.radians(-12))

# Chrome sphere to the left.
bpy.ops.mesh.primitive_uv_sphere_add(segments=64, ring_count=32, radius=0.42, location=(-1.25, -0.75, 0.42))
sph = bpy.context.active_object
sph.data.materials.append(CHROME)
for p in sph.data.polygons:
    p.use_smooth = True

# A strip of film lying on the floor in front: black base with sky-blue frames.
for i in range(7):
    x = -0.9 + i * 0.36
    box("base%d" % i, (0.36, 0.34, 0.012), (x, -1.75 + 0.06 * i, 0.006), STRIP, (0, 0, math.radians(8)))
    box("frame%d" % i, (0.26, 0.22, 0.014), (x, -1.75 + 0.06 * i, 0.008), FRAME, (0, 0, math.radians(8)))

# Floor.
bpy.ops.mesh.primitive_plane_add(size=40, location=(0, 0, 0))
floor = bpy.context.active_object
floor.data.materials.append(checker_material())

# Sky: deep blue at the zenith, cyan at the horizon.
world = bpy.data.worlds.new("sky")
sc.world = world
world.use_nodes = True
nt = world.node_tree
bg = next(n for n in nt.nodes if n.type == "BACKGROUND")
tc = nt.nodes.new("ShaderNodeTexCoord")
sep = nt.nodes.new("ShaderNodeSeparateXYZ")
ramp = nt.nodes.new("ShaderNodeValToRGB")
ramp.color_ramp.elements[0].position = 0.0
ramp.color_ramp.elements[0].color = lin("#000080")
ramp.color_ramp.elements[1].position = 0.3
ramp.color_ramp.elements[1].color = lin("#000000")
nt.links.new(tc.outputs["Generated"], sep.inputs[0])
nt.links.new(sep.outputs["Z"], ramp.inputs["Fac"])
nt.links.new(ramp.outputs["Color"], bg.inputs["Color"])
bg.inputs["Strength"].default_value = 1.0


def point(name, loc, energy):
    d = bpy.data.lights.new(name, "POINT")
    d.energy = energy
    d.shadow_soft_size = 0.0  # hard ray-traced shadows
    o = link(bpy.data.objects.new(name, d))
    o.location = loc


point("key", (-4.0, -5.0, 6.5), 2600)
point("fill", (5.0, -3.0, 3.0), 500)

cam_d = bpy.data.cameras.new("cam")
cam_d.lens = 40
cam = link(bpy.data.objects.new("cam", cam_d))
sc.camera = cam
cam.location = (1.4, -6.4, 2.25)
target = Vector((0.0, -0.4, 0.75))
cam.rotation_euler = (target - cam.location).to_track_quat("-Z", "Y").to_euler()
if W < H:
    cam_d.sensor_fit = "VERTICAL"
    cam_d.lens = 34

bpy.ops.render.render(write_still=True)
print("rendered", OUT)
