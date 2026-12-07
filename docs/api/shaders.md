# Shader API

Horizon has its own shader packs: WGSL written against stages of Horizon's renderer, checked before it runs. This
page is the **Horizon shader API**. A separate clean-room loader reads the existing `shaders/` pack format (its own
spec, not part of this API); both sit on the same renderer hooks. The earlier implementation was removed on
2026-10-24; this API was written from scratch after it.

## Overview: what a shader author will be able to do

Write WGSL against documented stages of Horizon's renderer, with typed inputs, options the player can change, a
reload as soon as a file is saved and an overlay that shows what each pass costs and draws. The renderer keeps
everything that makes it fast (culling, batching, LOD, the mesher); a pack changes how surfaces and light look, not
how the world is fed to the GPU.

## The design

- **A pack** is a folder or a zip with `horizon-shaders.toml` (id, name, version, the `api` line, the stages it
  uses, its options) and WGSL files. No preprocessor and no other shading language: WGSL is what wgpu validates and
  compiles for Vulkan, Metal and DirectX 12.
- **Stages, not pipelines.** A stage is a function with a fixed signature that the renderer calls inside its own pass,
  for example a terrain material (`fn material(input: TerrainInput) -> Surface`), the lighting of the visible
  surfaces, the sky, an optional shadow pass, and a chain of full-screen post passes ending in the frame. A pack
  that leaves a stage out gets vanilla's look for it.
- **Typed inputs.** Each stage receives structs (the frame: time, camera, sun and moon, weather, fog; the surface:
  position, normal, block and its light) whose WGSL is generated from the Rust types the renderer uploads. The
  generated reference lists every field with its unit and range, and a test fails when it drifts.
- **Options are WGSL `override` constants.** The manifest declares each option (on/off, a number in a range, a choice)
  with its default; the game shows them on the pack's settings screen and sets them when it builds the pipeline. No
  text substitution, and every option combination is validated the same way.
- **Hot reload.** The game watches the pack's folder. A saved file is validated with naga and the stage rebuilt; on an
  error the last good version keeps drawing and the error, with its file and line, is shown in the overlay.
- **Debug overlay.** GPU time per stage and pass (timestamp queries), the targets each pass writes (show any of them
  full-screen), the pack's options and its compile errors.
- **Budgets.** A pack declares the targets and passes it needs; the renderer refuses more than its limits, and the
  benchmark ([benchmark-report.md](../benchmark-report.md)) records the pack and its cost, so "fast" stays measured.
- **Off by default.** Without a pack the renderer is vanilla's look, and no pack code runs.

## The pack format (schema 1)

A pack is a folder, or the same files zipped as a `.hshader`, with `horizon-shaders.toml` at its root
(crate `horizon-shader-api`; the sample with every key is
`crates/horizon-shader-api/tests/samples/schema-1/`):

```toml
schema = 1                 # the manifest's format; a reader refuses schemas newer than it knows
id = "soft_light"          # [a-z0-9_]{1,64}: the settings key and the registry id
name = "Soft Light"
version = "1.0.0"
api = "0.2"                # the shader API line the WGSL is written for
post_opaque = true         # optional, let post passes read the world before translucent terrain
description = "..."        # optional, like authors and license
shared = ["common.wgsl"]   # optional: WGSL put before every stage's file, in order

[sky]                      # each stage is optional, but a pack has at least one
file = "sky.wgsl"
clouds = true              # optional: false when the pack draws its own clouds
sun = true                 # optional: false when the pack draws its own sun
moon = true                # optional: false when the pack draws its own moon
stars = true               # optional: false when the pack draws its own stars
sun_path_rotation = 0.0    # optional: the sun's and moon's path tilted by this many degrees (-90 to 90), as
                           # `sunPathRotation`: sun_direction, moon_direction, light_direction, the shadow
                           # camera and Minecraft's sun, moon and stars turn with it
sun_path_rotation_option = "tilt" # optional: an int option, or a choice of numbers, whose value replaces
                           # sun_path_rotation (each -90 to 90): the player picks the tilt
moon_period = 8.0          # optional: the moon keeps its own orbit, falling a whole turn behind the sun every this
                           # many days (1 to 1000): full at noon of day 0, new (on the sun) at noon of day
                           # moon_period / 2. moon_direction, light_direction by night and the shadow camera follow it
moon_period_option = "orbit" # optional: an option moon_period holds while it is not 0; while 0, Minecraft's moon
scale = 0.5                # optional: the sky drawn at this share of the world's size (1, 0.5 or 0.25) and
                           # stretched over it; a smooth sky costs a quarter or a sixteenth as much

[material]
file = "material.wgsl"
files = ["pbr.wgsl"]       # optional, on any stage: WGSL put after `shared`, before this stage's file

[vertex]                   # needs [material]: where corners of terrain are drawn, for the world and the shadow map; shares the material's module
file = "vertex.wgsl"

[frame]                    # optional
fog = "pack"               # optional: the pack fogs what its stages draw itself (Horizon does under "engine", the default)
dynamic_lights = true      # optional (0.2): the material and entity stages get dynamic_light, held and dropped items' light

[weather]                  # the colour of rain and snow streaks
file = "weather.wgsl"

[shadow]                   # optional, needs [material] or [[post]] (0.2: or [entity]): a shadow map from the sun (the moon by night)
resolution = 2048          # its side in texels, 256 to 8192
distance = 128.0           # half the side of the square it covers, in blocks, 32 to 512
solid_materials = [10]     # optional: [[materials]] ids drawn into the map whole, cutouts ignored
option = "shadows"         # optional: drawn while this option is not 0 (else always); off, there is no shadow pass
resolution_option = "shadow_resolution"   # optional: an int, or a choice of numbers, whose value replaces resolution
distance_option = "shadow_distance"       # optional: the same for distance
stage = true               # optional (0.2, preview), needs [material]: the material stage's `shadow` runs in the shadow pass
stage_option = "bounce"    # optional (0.2, preview), needs stage: the stage runs while this option is not 0
data = ["rgba8", "rgba16f"]  # optional (0.2, preview), needs stage: 1 or 2 targets beside the map that `shadow` writes

[[post]]                   # full-screen passes, in the order they run (12 at most)
file = "post/grade.wgsl"
name = "Colour grade"      # optional: the GPU time overlay's label
output = "bloom"           # optional, not on the last pass: writes this target, read by name in later passes
scale = 0.5                # optional, with output: 1, 0.5 or 0.25 of the world's size
when = "grading"           # optional (0.2, preview), not on the last pass: the pass runs while this option is not 0

[[options]]                # 64 at most; `id` is the WGSL `override` it sets
id = "saturation"
name = "Saturation"
type = "float"             # bool, float (min, max, step), int (min, max), choice (values)
default = 1.1
min = 0.0
max = 2.0
step = 0.05

[[materials]]              # 1024 at most: MaterialInput.material (and RayHit.material), the first entry that matches
id = 10                    # 1 to 65535; 0 is a sprite no entry names
sprites = ["block/*_leaves"]   # sprite names, any number of * each
blocks = ["oak_log", "grass_block:snowy=true", "#logs"]   # optional: the sprites these blocks' models draw with, where no entry's sprites name them; `#` a block tag
translucent = false        # optional: this id's sprites draw in the translucent pass, clear texels and all

[[pages]]                  # optional: the options page's layout, the first the one it opens on
id = "main"
name = "Sample"
items = ["page:colour", "", "profile"]   # a button opening a page, an empty slot, the Profile button (or an option's id)

[[pages]]
id = "colour"
name = "Colour"            # the page's title and its button's label
description = "How colourful the picture is."   # optional: the button's tooltip
columns = 1                # optional: 1 or 2 (default) buttons a row
items = ["saturation"]

[[profiles]]               # 16 at most: the Profile button steps through them in order
id = "low"
name = "Low"               # the button's value while the options match this profile
description = "For slower GPUs."   # optional: the button's tooltip
values = { saturation = 0.9 }   # options it sets (a choice by its value's name); the others keep theirs

[[textures]]               # 8 at most: a texture every stage reads as noise and noise_sampler
id = "noise"
file = "noise.png"         # a PNG, rgba8, up to 4096 a side
filter = "linear"          # optional: linear (default) or nearest
wrap = "repeat"            # optional: repeat (default) or clamp
depth = 1                  # optional: 1 (default), or 2 to 256 slices of a texture_3d<f32>, stacked top to bottom

[[textures]]
id = "table"
file = "table.bin"         # a raw file: texels little-endian, rows from the top, slice after slice
format = "r32f"            # r8, rg8, rgba8, r16f, rg16f, rgba16f, r32f, rg32f or rgba32f
size = [64, 64]            # width and height in texels; the file holds exactly width × height × depth texels
filter = "nearest"         # 32-bit float formats need nearest

[[lights]]                 # 256 at most: block_light_color's colour, the first entry that matches
color = [0.3, 0.7, 1.0]    # each channel 0 to 4
blocks = ["soul_*"]        # block names, any number of * each

[[particle_lights]]        # 32 at most: these particles join the frame's coloured lights
particles = ["firefly"]    # names, `firefly` or `minecraft:firefly`; the first entry naming one wins
color = [0.8, 0.9, 0.4]    # each channel 0 to 1; the particle's alpha is its intensity
reach = 4.0                # blocks, 0.25 to 16; the 16 nearest lights shine, read by MaterialInput.colored_light

[[tags]]                   # 32 at most: bit i of MaterialInput.tags (and RayHit.tags) is the i-th tag
id = "glass"
sprites = ["block/glass", "block/*_stained_glass"]   # sprite names, at most one * each

[[dimensions]]             # 64 at most: frame.dimension_key, the first entry that matches; 0 where none does
key = 1                    # 1 or more
dimensions = ["the_nether", "twilightforest:*"]   # dimension names (namespace minecraft when left out), any number of * each

[[biomes]]                 # 256 at most: frame.biome_key, the first entry that matches; 0 where none does
key = 1                    # 1 or more
biomes = ["swamp", "*_ocean", "terralith:*"]   # biome names (namespace minecraft when left out), any number of * each

[[entity_materials]]       # 64 at most, needs [entity]: EntityInput.entity_material, the first entry that matches; 0 where none does
id = 1                     # 1 to 65535
entities = ["iron_golem", "mymod:*"]   # optional: entity types (namespace minecraft when left out), any number of * each
block_entities = ["bell"]  # optional: the blocks of block entities, as entities; naming any costs frame time (below)
items = ["*_ingot"]        # optional: item ids, as entities; an entry needs entities, block_entities or items

[budget]
gpu_ms = 1.5               # optional: the GPU time the pack aims to add (0 to 16 ms)

[reflection]               # optional, needs [material]: when the water mirror (`reflection`) is drawn
option = "reflections"     # optional: drawn while this option is not 0 (else whenever the material reads it)

[displacement]             # optional, needs [material]: relief as geometry near the camera
distance = 12.0            # optional: how far, in blocks (4 to 32); eases out over the last quarter
cells = 16                 # optional: grid cells along a face's side (4 to 64)
option = "displacement_on" # optional: a bool option that turns it on (else always on)
cells_option = "cells"     # optional: a choice option of cell counts that replaces `cells`
steps_option = "steps"     # optional: a bool option: each cell a flat step with walls while it's on
```

Under `[displacement]` the faces of solid terrain whose textures have LabPBR heights (the normal map's alpha) are
cut into a grid near the camera, and each corner moves along the face's normal by the material stage's
`fn displacement(input: DisplacementInput) -> f32`: relief that is geometry, which hides itself, writes its
depth and is lit where it is. `MaterialInput.displaced` says how much of the relief a point already got that way,
so a parallax effect fades out where the geometry took over.

An option's `override` has the type of its kind: `bool`, `f32`, `i32`, or `u32` for a choice (the index of the
value). The pack holds only the manifest, the `.wgsl` files it names (each used, UTF-8, 256 KiB at most), the
files of its `[[textures]]`, `README.md`, `LICENSE` (`.md`, `.txt`) and `icon.png`, under plain paths, 8 MiB in
all. A `.hshader` is built the same way every time (files in path order, fixed dates), so a pack's SHA-256
depends only on its files.

`[[profiles]]` are presets, as OptiFine's and Iris's `profile.<name>`: a click on the Profile button sets the
options of the next profile (Shift steps back), and the button shows the profile the options match, or Custom when
they match none. A page shows the button where its `items` say `"profile"`, which needs `[[profiles]]`; on a
pack without `[[pages]]` the button comes first, before the options. Each of `values` must be one of its option's
values: a bool, a number in the option's range, or a choice by its value's name.

`[[textures]]` cover Iris's custom textures: a PNG (`rgba8`) up to 4096 texels a side, a 3D texture (`depth` 2 to
256, at most 256 a side, declared as `texture_3d<f32>`), or a raw `.bin` file in one of nine formats. 32-bit float
formats aren't filtered on every device, so they need `filter = "nearest"` and are sampled without filtering.

Native selections are saved as `horizon:<id>`; option values live in
`shaderpacks/.horizon-options/<id>.txt`. Updates and file renames keep both. Existing filename
selections and sidecars are imported without deleting the originals; after an update has removed
the old file, migration recognizes the launcher's `<id>-<version>.hshader` names. An arbitrary
removed filename cannot be mapped back to an ID. If several installed packs share an ID, the first
filename in lexical order is used and listed. The `HORIZON_SHADER_PACK` development override still
names an exact filesystem path; `shaders/` packs still use filenames.

<a id="shader-api-02-experimental"></a>

## Shader API 0.2

0.2 is the line this build serves, the line for linear light and HDR
([hdr-linear-light.md](../design/hdr-linear-light.md)): `horizon-shader check` and `pack` take it, the game draws it
and the registry lists it. A pack for another line is refused (`needs shader API 0.1; this Horizon serves 0.2`).
The launcher goes by the game it installed, not by its own build: it asks that game for its lines
(`--launch-api`, `content.shader.api`) and offers and installs a registry pack made for one of them.
A pack draws the world
into a float frame where the device can (else the 8-bit one): the frame follows the picked pack,
rebuilding the renderer and remeshing the world when needed. A refused or missing pack, or one whose owner mod is off,
uses the no-pack frame; a running pack whose new version fails in a stage keeps its frame, and its last good version
keeps drawing. What a pack works with:

- **Linear light.** Every colour a stage reads or returns is linear light, 1.0 at paper white and more brighter. Horizon
  decodes vanilla's values with a 2.2 power and encodes the results the frame stores. Depth, normals, light levels,
  `emission`, the LabPBR maps and `[[textures]]` stay data. `[[lights]]` and `[[particle_lights]]` colours are still
  written in vanilla's gamma, and Horizon decodes them. Alpha is coverage only, and a post pass's alpha is ignored
  unless the pass has an `output`, whose target keeps it.
- **The display in `Frame`:** `hdr`, `headroom`, `paper_white`, `peak` and `black_level`, after `shadow_center_texel`.
  With HDR on, where the device keeps the HUD on a layer of its own, they are the display's, and the pack's picture is
  shown in HDR, with the HUD laid over it as without a pack. Otherwise they are SDR's (`hdr` 0, `headroom` 1,
  `paper_white` and `peak` 80, `black_level` 0), and the picture ends on an 8-bit frame before the camera overlays
  and the HUD. Horizon lifts the shadows onto `black_level` after `[tonemap]`.
- **The world in `Frame`**, after `previous_jitter`, for a pack whose files name one of them: the camera's block as
  integers and its place in it (`camera_block`, `camera_fraction`), exact at any distance from the origin; the
  dimension's facts (`has_skylight`, `has_ceiling`, `min_y`, `world_height`, `logical_height`, `cloud_height`,
  `ambient_light`) and its `[[dimensions]]` key (`dimension_key`); the nearest lightning bolt (`lightning`) and the
  End's sky flash (`end_flash`, `end_flash_direction`).
- **The player in `Frame`**, after the world's fields and declared with them (Iris's player uniforms):
  `health`, `food`, `air` and `armor` as fractions 0..1 (armour over 50, as Iris's), -1 in creative and spectator;
  `max_health` in points, -1 in creative and spectator; the cave `mood`; `held_item`, the `[[entity_materials]]`
  ids of the items in the main (`x`) and off hand (`y`); `held_light`, the light level 0..15 each would give when
  placed; `biome_key`, the camera's biome's `[[biomes]]` key (0 where none matches or the chunk isn't loaded); and
  `u32` flags, 1 or 0: `is_hurt`, `is_burning`, `is_sneaking`, `is_sprinting`, `is_swimming`, `is_gliding`,
  `is_spectator`, `is_invisible` (spectators too), `is_riding`, `is_on_ground`, `right_handed`, `first_person`.
  With them `Frame` is 1056 bytes; the world's and the player's fields take the last 192.
- **`[tonemap]`**, `fn tonemap(input: TonemapInput) -> vec3<f32>`: the post chain's picture in, the picture for the
  display out, from 0 to `frame.headroom`, once per pixel of the window. Without it a pack gets Horizon's curve, the
  one HDR uses without a pack; one or the other runs, never both.
- **`[frame] blend`**: `"gamma"` (the default) or `"linear"`, what the frame stores and so how see-through draws
  blend. Under `"linear"` the frame holds linear light: the stages' results are stored as they are and Horizon's own
  draws are decoded, so glass, water and smoke blend as light does and solid surfaces look as under `"gamma"`. A stage
  sees the same values either way. Where the device can't draw a float frame the pack draws on an 8-bit one, in
  gamma. Resource packs' `core/sky`, `core/stars` and `core/rendertype_lines` shaders write gamma, so under
  `"linear"` Horizon's own sky, stars and block outline draw in their place.
- **`[entity]`**, `fn entity(input: EntityInput) -> Surface`: the lit colour of what is no block terrain (entities,
  block entities, dropped, framed and displayed items, the first-person hand, particles; `input.kind` says which),
  from its texture, tint, vanilla's shade and hurt flash, its light and a normal, with the material stage's shadow
  maps and coloured lights. It returns the material stage's `Surface`, so a pack lights both with one function. The
  game draws entities, block entities, items (`kind` 2) and opaque and translucent particles (`kind` 4) through it.
  Translucent items (stained glass, ice, slime block) and translucent particles keep Horizon's blend and depth
  writes; a translucent item a mob holds takes the mob's `kind` and id. Improved transparency never runs while a
  native pack is on (as Iris turns off Fabulous), so this holds with the option on too. Additive draws (resource
  packs' Polytone particles, the ender dragon's eyes and death rays) come as glows, `kind` 5. The
  reference lists what else stays Horizon's. Items and particles are not in the ray scene's entity layer.
- **The first-person hand** (`kind` 3), and what it holds, goes through the stage too, drawn at the end of the world
  pass, before the post stages, with its depth in the nearest half of the reversed range: it stays in front of the
  world, and a post stage reads it as within a tenth of a block. Under `[entity] surface = true` it writes the
  colour alone, as the translucent items and particles and the glows do. Horizon draws the hand over the finished
  frame instead, as without a pack, with frame generation (the hand goes over each frame it makes, after the
  tonemap), while a native mod hooks `world_drawn` (the mod draws after the world, so the hand would go under it),
  and for a pack that draws its own hand.
- **`[[entity_materials]]`**: an id from 1 to 65535 per entity type (`entities`), block entity's block
  (`block_entities`) or item (`items`), read as `EntityInput.entity_material` (`u32`) by a pack whose files name it,
  like the light-source fields. The first entry that matches wins; what no entry names is 0, and so are the arm,
  a hand a mod draws, and particles. An item held in the first-person hand has its item's id. The renderer uploads one id per quad of the entity buffer to a storage buffer
  the stage's vertex entry reads (group 2), only for a pack that names `entity_material`. Naming any
  `block_entities` makes Horizon draw every block entity one by one each frame, instead of keeping signs, chests,
  banners and the other cached ones on the GPU, which costs frame time where there are many. A pack that doesn't
  name `entity_material` composes the same WGSL as before.
- **`[frame] primaries`**: `"bt709"` (the default) or `"bt2020"`, the primaries of every colour a stage reads or
  returns. BT.2020 holds colours outside sRGB, which HDR displays show. It needs `blend = "linear"`. `Frame` says
  which in `primaries`, with that space's luminance weights in `luminance`, after `black_level`. `"bt2020"` passes
  the check, but the game doesn't serve it yet.
- **`[motion]`** (no keys, needs `[[post]]`): every post pass gets `fn motion_at(texel: vec2<i32>) -> MotionData`, how
  each pixel's surface moved since last frame, for temporal passes. The check takes it, but **the game doesn't draw
  it yet** and refuses a pack that has it.
- **`[material] coverage`**: `"engine"` (the default) or `"pack"`, whose alpha decides which points of terrain are
  drawn. Under `"engine"` solid and cutout terrain keep Horizon's alpha test on the texture's alpha and ignore the
  returned alpha, translucent terrain is cut on the texture's alpha too and takes the returned alpha as its opacity,
  and the check refuses a `discard` reachable from `material`. Under `"pack"` the returned alpha drives the alpha
  test and the stage may `discard`.
- **`[entity] coverage`**: the same for the entity stage. Under `"engine"` (the default) an entity keeps Horizon's
  coverage: the texture's alpha times the layer's opacity is cut below 0.1 and blends, the returned alpha is ignored,
  and the check refuses a `discard` reachable from `entity`. Under `"pack"` the returned alpha is cut and blends, and
  the stage may `discard`. Dissolve masks and culling are Horizon's under either.
- **`[frame] jitter`**: `false` (the default), `true`, or an option's id (on while it isn't 0). While the pack's
  `[[post]]` chain draws the frame, Horizon moves the world's projection every frame by TAA's Halton offset and says
  it in `frame.jitter` and `frame.previous_jitter`, for a temporal pass of the pack's own; Horizon adds no resolve,
  history or upscaling for it. Under a pack the renderer resolves it changes nothing
  ([reference](shaders-reference-0.2.md#frame-jitter)).
- **`[frame] fog`**: `"engine"` (the default) or `"pack"`, which fogs what its stages draw itself. Under `"pack"`
  Horizon skips its fog on what `material` and `entity` return, and every stage gets `vanilla_fog(position)`,
  vanilla's fog at a point, with the frame's two fog distances it reads (`fog_environment`, `fog_render`), so a pack
  can start from vanilla's fog and change it. What Horizon draws itself (clouds, the hand where it isn't drawn through
  the stage, glows under `[entity] surface`) keeps vanilla's fog.
- **`[frame] dynamic_lights = true`** (0.2): the material and entity stages get `dynamic_light(position, normal)`, the
  light that light-giving items held by the player or a mob, dropped items and entities on fire give a point: the 16
  nearest the camera spread one level a block through what lets light through, as block light does, so walls stop
  them, on a 64-block grid round the camera's block (`dynamic_light_volume`, binding 14): the level there and the
  `[[lights]]` colour scaled to the level at the source, so a pack knows how far each light came; where two lights
  reach a block, it keeps the brighter by the inverse square of the blocks each came. The light engine never sees them; the pack adds them to block light as it likes. `frame.dynamic_lights`
  lists the same lights without walls, for any pack that names it.

```toml
[tonemap]                  # optional: the pack's own tone curve
file = "tonemap.wgsl"

[material]
file = "material.wgsl"
coverage = "engine"        # optional: engine (default) or pack, when the material cuts its own holes
surface_albedo = false     # optional: true gives it `set_surface_albedo`, and post `albedo_at` (no terrain MSAA)

[entity]                   # optional: the colour of entities, block entities, items, particles and the hand
file = "entity.wgsl"
coverage = "engine"        # optional: engine (default) or pack, when the stage cuts or fades entities itself
surface = true             # optional, default false: the stage gets `set_surface`, and `surface_at` reads entities too

[frame]
blend = "gamma"            # optional: gamma (default) or linear
primaries = "bt709"        # optional: bt709 (default) or bt2020, which needs blend = "linear"
fog = "engine"             # optional: engine (default) or pack, when the pack fogs what its stages draw
jitter = false             # optional: true (or an option's id) moves the world by TAA's offset under the pack's [[post]] chain

[ray_tracing]              # optional, needs [[post]], [[before_world]], [material] or [entity]: the post stage gets `trace` and `trace_any`, other supported stages get them where they call them
lights = true              # optional, default false: the light sources (`ray_lights_near`, `ray_light`) in the stages that name them
step = true                # optional, default false: `trace_step`, a ray query whose per-surface rule is the pack's `ray_step`, in the stages that name it
[motion]                   # optional, needs [[post]]: the post stage's motion guide (not drawn yet)
```

API 0.1, the gamma line before it, is retired. To move a pack over, set `api = "0.2"` and treat every colour as
linear light: decode a constant written for display values with a 2.2 power, compute luminance with
`frame.luminance`, and stop returning `input.color.a` from post passes (their alpha is ignored, but for one with an `output`). The example pack,
`crates/horizon-shader-api/packs/golden_hour`, was moved this way. `packs/traced_shadows` and
`packs/traced_water` are the smallest packs that trace rays, from a post pass and from the material stage
([the guide](../shaders.md#ray-tracing)); `packs/traced_lights` lights a post pass with the block light sources. `packs/horizon_hdr` is Horizon's own HDR look as a pack, from the look file
the renderer's own shaders start with: it reads the light-source fields, `frame.full_lightmap` and `lit_tint`
(changelog, 2026-11-19), and its README lists what a pack can't draw of the look yet.

A 0.2 pack from before 2026-11-16 moves to the terrain's own inputs so: where it drew vanilla's colour with
`input.tint` or `hit.tint`, it reads `shaded_tint` (the old value, the shade and ambient occlusion in it), or lights
with `tint`, `shade` and `ao` apart; `[material] fog = false` becomes `[frame] fog = "pack"`; `frame.fog_start` and
`fog_end` become `fog_environment` and `fog_render`; the post stage's `history` becomes a
`[[resource]]` with `keep = "view"` that a pass writes as its `output` and reads as `<name>_previous` next frame; and
`EntityInput.emission` is `full_light`. A terrain hit's `emission` is the block's light level over 15 from
2026-11-18, as `input.emission`, no longer its brightness class. `shaded_tint` and `MaterialInput.emission` take no
look storage, and reading them triggers no remesh (a pack's LabPBR maps still can, the first time one starts); reading `tint`, `shade`, `ao` or `face` makes the world
load again when the pack starts and terrain take a third again its memory.

## Testing a pack frame by frame

`horizon-ctl screenshot-sequence FRAMES STEP_MS PATH`, under `HORIZON_STILL`, starts the running pack over and draws
its first FRAMES frames on a set clock: frame n has `frame_index` n, `time` (n - 1) × STEP_MS / 1000 and `delta_time`
STEP_MS / 1000 (0 on frame 1; STEP_MS may be a decimal, `16.666667` for 60 fps), and the eased values start as in
a pack just loaded. The last frame is written as a PNG, the same bytes every run on the same build, GPU
and driver. Packs in the `shaders/` format get the same (`frameCounter`, `frameTimeCounter`, `frameTime`). How to use
it: [the guide](../shaders.md#testing-a-pack-frame-by-frame).

## Guide, reference and examples

- [shaders-reference-0.2.md](shaders-reference-0.2.md): every stage's signature, input and output structs, resources
  and helpers, the frame's fields with their units, option types and limits, generated from
  `crates/horizon-shader-api`.
- [The guide](../shaders.md): making a pack with `horizon-shader new`, `check` and `pack`; the templates and the
  example pack (`crates/horizon-shader-api/packs/golden_hour`).

## Stability

API 0.2 is final, at the preview level of [stability.md](stability.md): #17834 was its last breaking change. What
the reference says stays: additions and fixes toward it go on in 0.2, and a change that breaks a 0.2 pack only comes
with a new line, 0.3, after a deprecation while the game still serves 0.2. API 0.1 has ended: it is refused since #15886,
when 0.2 went on by default ([hdr-linear-light.md](../design/hdr-linear-light.md), step 5).

## Not there yet

An overlay showing what each pass draws (F3 already shows what each costs). Block entities kept on the GPU (chests, banners) cast no shadow into
a pack's shadow map yet. Motion vectors (`[motion]`) pass the check but aren't drawn; Iris has none either (its
packs reproject from depth and the previous matrices, which `Frame` has).

## Changelog

- 2026-12-06: API 0.2 (addition, preview): the entity stage's `entity_normal_map(uv)` and
  `entity_specular_map(uv)` read the resource packs' LabPBR maps beside an entity's, item's or block entity's
  texture (one texel, nearest), as `block_normal_map` and `block_specular_map` read terrain's. Only a pack whose
  files name one gets them; its frame group then binds the maps at bindings 64 and 65. The block maps also reach
  layers past the device's layers per array now (a pack with thousands of connected-texture variants).
- 2026-12-05: API 0.2 (addition, preview): `[sky] sun_path_rotation_option`, an int option or a choice of numbers
  (each -90 to 90) whose value replaces `sun_path_rotation`, so the player picks the tilt of the sun's and moon's
  path. Changing it rebuilds the pack, as any option does.
- 2026-12-04: API 0.2 (addition, preview): `[shadow] stage = true` runs the material stage's
  `fn shadow(input: ShadowInput) -> vec4<f32>` in the shadow pass, for terrain, translucent terrain and entities;
  `[shadow] data` gives it one or two targets beside the map (`rgba8` or `rgba16f`), `shadow_data0` and
  `shadow_data1`, which the material, entity, post and compute stages read (the second is set with
  `set_shadow_data1`). The engine's own shadow pass is unchanged for a pack without it. `[shadow] stage_option`
  names an option the stage runs under: off, the pass is the engine's own (the Shadow Cache may keep it, which it
  never does while the stage runs) and the data targets hold 0.
- 2026-12-04: API 0.2 (addition, preview): among the world's fields, `frame.date` and `clock` (the player's
  computer's), `boss_battle`, `selected_block` and `selected_block_material` (the block the crosshair is on and its
  `[[materials]]` id), and `vehicle` (the `[[entity_materials]]` id of what the player rides).
- 2026-12-04: API 0.2 (addition, preview): `[[materials]] blocks` takes block tags, `#logs` or `#c:ores`, as the
  world's tags have them; the pack is built again when they change.
- 2026-12-04: API 0.2 (fix, preview): `frame.dimension` is 2 in a dimension a data pack or a mod adds, and 1 in the
  End whether Horizon draws the End's sky or not, as the reference said; it went by which sky and lighting drew.
- 2026-12-04: API 0.2 (addition, preview): `[material] surface_albedo = true`, a second surface target for deferred
  lighting: the material stage's `set_surface_albedo(albedo, light, ao)` stores the colour before light, block and
  sky light and ambient occlusion (8 bits each), and post and compute passes read it with `albedo_at(texel)`
  (`scene_albedo`, binding 12) where `surface_at` has its point. Under `[entity] surface = true` entities store
  their texture's colour times their tint and their light. A pack with the key draws its terrain single-sampled
  (no 4x MSAA), as under `[displacement]`.
- 2026-12-04: API 0.2 (change, preview): under `[entity] surface = true` the first-person hand, translucent items
  and particles and the glows go through the stage too, writing the colour alone; they were Horizon's.
- 2026-12-04: API 0.2 (addition, preview): `EntityInput.kind` 5, glows added onto the picture: a resource pack's
  glowing particles and the ender dragon's eyes go through the entity stage, added on (no depth writes) as Horizon
  draws them. Fog fades them out; a glowing particle takes the fog's colour, as particles do. Not under
  `[entity] surface`. Later the same day the dragon's death rays joined them, writing depth as Horizon draws them.
- 2026-12-04: API 0.2 (addition, preview): `when = "<option>"` on `[[post]]`, `[[before_world]]` and `[[resource]]`
  entries. While the option is 0 (a bool off), the pass doesn't run: the chain goes on from the picture before it,
  and its `output` keeps what it held (zeros). A resource whose option is 0 is made 1×1, zeros, for the passes that
  still bind it. Not on the last deferred pass or the last pass after them, which draw their picture. An option that
  only `when` names needs no `override`. Changing the option rebuilds the pack, as any option does.
- 2026-12-04: API 0.2 (fix): a post chain whose textures find no room in video memory draws nothing until there is,
  instead of keeping groups that bind what was never made and panicking on a later frame.
- 2026-12-04: API 0.2 (addition, preview): `[frame] dynamic_lights = true` gives the material and entity stages
  `dynamic_light`, the moving lights spread round walls in their `[[lights]]` colours.
- 2026-12-04: API 0.2 (addition, preview): `frame.dynamic_lights` and `dynamic_light_count`, among the world's
  fields: the 16 nearest light-giving items held or dropped and burning entities, gathered while a Horizon pack runs.
- 2026-12-04: API 0.2 (change, preview): a pack may chain 100 deferred post passes and 100 after them, not 12 in all
  (Iris's 100 `deferred` and 100 `composite` programs).
- 2026-12-04: API 0.2 (change and addition, preview): `set_surface` packs tighter, `smoothness` to 8 bits and `data`
  to a bfloat16 (8 significant bits), and `[material] surface_material = true` brings `set_surface_material(reflectance,
  porosity, emission, id)`: LabPBR's specular green, blue and alpha (8 bits each) and 16 bits of the pack's own, read
  back as `SurfaceData`'s new fields, in the same target. Entities store 0 for them.
- 2026-12-04: API 0.2 (change, preview): where the last deferred pass discards, the world keeps its colour (it was
  black), so a pass that changes only some of the world writes only those pixels.
- 2026-12-03: API 0.2 (addition, preview): `[[post]] deferred = true`, Iris's `deferred` programs. The deferred
  passes come first in `[[post]]` (raster passes, never all of them) and run where the world stops before
  translucent terrain: `scene_color` and `scene_depth` are the sky and opaque world, `scene_surface` what the
  material wrote. The last of them (no `output` or `scale`) draws the world's picture, which translucent terrain and
  the other passes then draw over; `opaque_color` is taken after them, and they don't declare it.
- 2026-12-03: API 0.2 (change, preview): a pack may declare 16 `[[resource]]` entries, not 8 (Iris has 16
  colortex). They moved to bindings 96 to 127 of group 3 (resource i at 96 + 2i, its `_previous` at 97 + 2i), clear of
  the scene's light sources (80) and looks (81), which resources 8 and up would have taken. A pass that binds more
  than the device takes is still refused with the count, as before.
- 2026-12-03: API 0.2 (additions, preview): the player's fields in `Frame`, declared with the world's for a pack
  whose files name one of them (`Frame` 1056 bytes): `health`, `food`, `air`, `armor`, `max_health`, `mood`,
  `held_item`, `held_light`, `biome_key` and the flags `is_hurt` to `first_person` (Iris's `currentPlayerHealth`,
  `playerMood`, `heldItemId`, `heldBlockLightValue`, `biome`, `is_hurt`, `firstPersonCamera` and the rest).
  `[[biomes]]`, 256 at most: `key` (1 or more) for the biomes its `biomes` names; the first entry that matches gives
  `frame.biome_key`, 0 where none does. `[[profiles]]`, 16 at most: `id`, `name`, `description` and `values`, the
  Profile button's presets, with the page item `"profile"`. `[[textures]]`: PNGs up to 4096 a side (from 2048),
  `depth` for 3D textures (`texture_3d<f32>`, 256 a side at most), raw `.bin` files with `format` and `size`.
  Packs without them are unchanged.
- 2026-12-03: API 0.2 (additions, preview): the `[entity]` stage lights dropped, framed and displayed items
  (`kind` 2), opaque and translucent particles (`kind` 4) and the first-person hand (`kind` 3, drawn at the end of
  the world pass, before the post stages, in the nearest half of the depth range; not under `[entity] surface`,
  frame generation, a native mod's `world_drawn` hook or a pack that draws its own hand). Translucent items and
  particles keep Horizon's blend and depth writes; additive particles stay Horizon's. `[[entity_materials]]` takes `items` (item ids, as `entities`); an entry needs
  `entities`, `block_entities` or `items`; ids go to 65535 (from 7), read from a per-quad buffer at group 2 by a
  pack that names `entity_material`. Items held in the first-person hand have their item's id; the arm, a hand a
  mod draws and particles have 0. Packs that don't name `entity_material` compose the same WGSL.
- 2026-12-03: API 0.2 (addition, preview): `[[entity_materials]]`, 64 at most, needs `[entity]`: `id` (1 to 7) for
  the entity types its `entities` names and the block entities of the blocks its `block_entities` names
  (`spider`, `mymod:*`, `*_sign`; the namespace `minecraft` when left out); the first entry that matches gives
  `EntityInput.entity_material`, declared for a pack whose files name it, 0 where none does and for items, the hand
  and particles. Naming `block_entities` draws block entities one by one each frame, off the GPU cache. Packs
  without them are unchanged.
- 2026-12-03: API 0.2 (additions, preview): the world's fields in `Frame`, after `previous_jitter` and declared
  for a pack whose files name one of them: `camera_block` and `camera_fraction` (Iris's `cameraPositionInt` and
  `cameraPositionFract`), `has_skylight`, `has_ceiling`, `lightning` (the nearest bolt's foot, camera-relative,
  `w` 1 while there is one), `end_flash_direction`, `end_flash`, `min_y`, `world_height`, `logical_height`,
  `cloud_height`, `ambient_light` and `dimension_key`. `[[dimensions]]`, 64 at most: `key` (1 or more) for the
  dimensions its `dimensions` names (`the_nether`, `twilightforest:*`; the namespace `minecraft` when left out);
  the first entry that matches gives `frame.dimension_key`, 0 where none does. Packs without them are unchanged.
- 2026-12-02: API 0.2 (additions, preview): `frame.day_count`, whole days since the world began, beside
  `moon_phase` and declared like it (a pack whose files name `moon_phase` or `day_count`). `[sky] scale`, 0.5 or
  0.25 (1 when absent): the sky stage is drawn at that share of the world's size, in a pass of its own, and
  stretched over the world; the sun, moon and stars Minecraft draws stay sharp over it. The Shadow Cache
  (`shadowCache`) now keeps a native pack's terrain shadow map while the shadow camera's matrix, the scene and the
  light's draw lists stay as they were, and draws only the entities again; never for a pack with `[vertex]` or
  `[displacement]`. `horizon-ctl options-set pickedShaderPack PACK` picks a shader pack. Packs without the keys
  are unchanged.
- 2026-12-02: API 0.2 (addition, preview): `[sky] moon_period`, days from 1 to 1000 (none when absent), and
  `moon_period_option`, an option it holds while that is not 0: the moon keeps its own orbit, falling a whole turn
  behind the sun every `moon_period` days, full at noon of day 0 and new at noon of day `moon_period / 2`.
  `moon_direction`, `light_direction` by night and the shadow camera follow it, so a pack whose sky draws its own
  moon on an orbit casts night shadows from that moon. Minecraft's moon drawn over the sky doesn't move. A pack
  without the key is unchanged.
- 2026-11-24: API 0.2 (addition, experimental): `[frame] jitter` (off by default), `true` or an option's id: under
  the pack's own `[[post]]` chain the world moves by TAA's sub-pixel offset every frame, read in `frame.jitter` and
  `frame.previous_jitter`, so a temporal pass has sub-pixel detail to gather (#20296). A pack without the key is
  unchanged. Older 0.2 builds refuse unknown `[frame]` keys, so a pack that sets it doesn't load there.
- 2026-11-24: API 0.2 (fix, experimental): a post pass with an `output`, a target of the pack's own or a kept
  texture, keeps the alpha it returns; before, only a kept texture's did (#20563).
- API 0.2 (addition): `post_opaque = true` lets native post passes read the pre-translucent
  color and depth. They reuse the material stage's capture, and only packs that read it request
  that capture (#3734).
- 2026-11-22: API 0.2 (addition, preview; first build: Nightly `TBD`): `[entity] surface = true` (off by default)
  gives the entity stage `set_surface`, the material stage's, and the entities it lights write the surface target the
  post stage's `surface_at` and `scene_surface` read: where an entity shows, `present` is true and holds its normal
  (the triangle's where `entity` leaves it unset), smoothness and `data`, so traced light, denoisers and probes can
  treat entities like solid terrain. Translucent entities store their frontmost point; quads Horizon draws itself
  (beacon beams, End portals) and mods' prepared models store none. A pack without the key is drawn and checked as
  before, its prelude has no new name, and the surface target stays 1x1 unless its material calls `set_surface`.

- 2026-11-22: API 0.2 (addition, preview): `[sky] sun_path_rotation`, degrees from -90 to 90 (0 when absent): the
  tilt of the sun's and moon's path, as `shaders/` packs' `sunPathRotation`. It turns `sun_direction`,
  `moon_direction`, `light_direction`, the shadow camera and the sun, moon and stars Minecraft draws over the pack's
  sky (nothing turns under the End sky). A pack without the key is unchanged.
- 2026-11-21: API 0.2 (additions, preview; first build: Nightly `TBD`): the candidate step, under `[ray_tracing]`
  with its second key, `step = true` (off by default). A stage whose files name `trace_step`, `RayCandidate`, a
  `candidate_` function or a `RAY_PASS`/`RAY_STOP`/`RAY_END` action defines `struct RayState` and `fn ray_step(c:
  RayCandidate, state: ptr<function, RayState>) -> u32`, and `trace_step` hands it every surface of one ray query, in
  no set order ([the guide](../shaders.md#candidate-steps)); `trace_light` of #19249 is a step of a few lines. A pack
  without the key sees the same prelude as before, and its own names stay its own.
- 2026-11-20: API 0.2 (additions, preview): the light sources, under `[ray_tracing]` with its first key,
  `lights = true` (off by default). A stage whose files name `ray_lights_near`, `ray_light`, `ray_light_at`,
  `ray_light_count` or `RayLight` gets the light-giving blocks around the camera (`RayLight`: `position`, `level`,
  `color`, `material`; up to 1024, nearest first; fluids left out) and a grid of 8-block cells listing the sources that
  reach each, so a pass aims shadow rays at a few sources ([the guide](../shaders.md#light-sources)); only such a pass
  binds them (binding 80). A pack without the key sees the same prelude as before, and its own names stay its own.
- 2026-11-19: API 0.2 (change, preview): under a pack without `[[post]]` whose frame holds gamma light and whose
  `[tonemap]`, if it has one, never reads `previous`, TAA upscaling and its sharpening apply too (#16126 step 7): the
  world draws smaller, `frame.resolution` stays its size, `input.color` samples the picture TAA rebuilt, and the
  sharpening runs before the decode and the tone curve. A `[tonemap]` that reads `previous` keeps TAA at the world's
  size. With TAA or upscaling off, upscaling and sharpening change nothing. Under every pack, TAA or not,
  `frame.projection` is now the lens the world is drawn with, of the window's aspect, where it was made again from the world's rounded size: at a resolution scale that rounds unevenly,
  a position rebuilt from depth no longer drifts sideways.
- 2026-11-19: API 0.2 (change, preview): a pack without `[[post]]` whose frame holds gamma light also gets the
  player's TAA, at the world's size (#16126 step 7); `frame.jitter` and `frame.previous_jitter` then carry its offset.
  TAA upscaling and its sharpening stay off, and under any other pack TAA is off. With TAA off nothing changes. A pack
  must never write an infinite value into the world's frame: TAA's history would carry it.
- 2026-11-19: API 0.2 (additions, preview): `frame.jitter`, the world's sub-pixel offset this frame in clip space,
  which `frame.projection` leaves out, and `frame.previous_jitter`, last frame's, declared only for a pack whose files
  name either, at the end of `Frame`. Both are `(0, 0)` while the world isn't jittered, today in every pack's frame. A
  pack that names neither sees the same prelude as before, and its picture is unchanged.
- 2026-11-19: API 0.2 (addition, preview): a pack without `[[post]]` whose frame holds gamma light (not
  `blend = "linear"` on the float frame) gets the player's FXAA, at the world's size, before its `[tonemap]` (#16126
  step 6). TAA and upscaling stay off under every pack, and a pack with a post chain is unchanged. With FXAA off
  nothing changes.
- 2026-11-19: API 0.2 (addition, preview): `MaterialInput.lit_tint`, vanilla's lit vertex colour as Horizon's terrain
  draws it: `shaded_tint` times the lightmap (coloured lights added under it) at each corner, then smoothed over the
  face, so `albedo * lit_tint` is vanilla's lit colour where multiplying the two smoothed apart is not (6.6 steps of
  255 off at an occluded corner beside a torch). Decoded as `shaded_tint` is, declared after the light-source fields
  and before `shaded_tint` only for a pack whose files name it. It takes one varying, the terrain's last on the weakest
  GPUs, and no look storage; a pack that doesn't name it sees the same prelude and entry points as before, and its
  picture is unchanged. `packs/horizon_hdr` draws its blocks with it.
- 2026-11-19: API 0.2 (additions, preview): what Horizon's own HDR look reads of light sources, for a pack that
  draws it. `MaterialInput.light_source_tier` (0 none, 1 low to 4 very bright), `light_source_whole` (the whole sprite
  shines) and `light_source_threshold` (the brightness a texel of the sprite must reach to shine), and
  `EntityInput.light_source_tier`, declared after their other fields (before `shaded_tint`) only for a pack whose
  files name one of the three; and `frame.full_lightmap`, the lightmap at full block and sky light, declared only for
  a pack whose files name it, at the end of `Frame`. The vertex, the sprite and the lightmap already hold them: they
  cost no vertex data, no look storage and no reload. A pack that names none of them sees the same prelude and entry
  points as before, and its picture is unchanged.
- 2026-11-18: API 0.2 (terrain ray-hit fix): a terrain hit's `tint`, `shade` and `ao` match
  `MaterialInput` when a usable look record is available. Reading any of them queues fresh meshes for
  loaded sections and costs eight bytes per face in CPU memory for loaded sections and in video
  memory within the ray scene's reach. Without a usable record, `tint` uses the baked vertex
  colour, with `shade` and `ao` both 1. `shaded_tint` and `emission` come from the vertex.
- 2026-11-18: API 0.2 (preview), a fix toward the reference: a terrain hit's `RayHit.emission` is its block's light
  level over 15, as `MaterialInput.emission` (one candle 3/15, a lantern 1), no longer its brightness class (7/15,
  14/15 or 1); an entity hit's stays 0. `MaterialInput.emission` comes with the vertex, as `shaded_tint` does: of
  the terrain's inputs only `tint`, `shade`, `ao` and `face` turn on terrain look storage, which can make the world
  load again when a pack starts and needs a vertex stage that reads storage buffers. A pack that reads `emission` and
  none of them pays none of that, and terrain takes a third again its memory for them, not half. No WGSL name
  changes.
- 2026-11-18: API 0.2 is final (preview): #17834 was the last change that breaks a 0.2 pack. A breaking change now
  starts 0.3, after a deprecation. No WGSL or manifest change.
- 2026-11-17: API 0.2 (experimental, #18023): an R-relative kept texture takes its two versions at their size of the
  post targets' budget, `2 × scale² × bytes a texel / 8` render-size `rgba16float` textures, instead of 2 at any
  format and scale: `rgba16float` at scale 0.5 takes 0.5, `r32uint` at scale 1 takes 1. Packs that keep small
  textures fit where they were refused. A `rgba32float` or `rgba32uint` one at scale 1 takes 4 where it took 2, so a
  pack whose post targets took more than 4 with one of those, or two of them, is now refused; no WGSL name changes.
- 2026-11-16: API 0.2 (**breaking**, experimental): the terrain's own inputs. `MaterialInput` and `VertexInput` have
  the quad's `tint` without its shade and ambient occlusion, the face's `shade`, the corner's `ao` and its `face`;
  `MaterialInput.emission` is the block state's light level over 15 (one candle 3/15, four 12/15); `VertexInput.fluid`
  is 2 for lava. A pack whose material or vertex stage reads `tint`, `shade`, `ao`, `face` or `emission` makes the
  world load again when it starts, and terrain takes half again its memory; a device whose vertex stage reads no
  storage buffers refuses it. A pack that names `shaded_tint` gets the old `tint` last in `MaterialInput`,
  `VertexInput` and `RayHit`, free (on an entity hit, its `tint` times its `shade`). `RayHit` gains `shade`, `ao` and
  `back` and is ordered as the reference lists it; an entity hit has vanilla's entity shade, the Nether's in the
  Nether. A terrain hit's `tint`, `shade` and `ao` change value, not type, in a later version (to what
  `MaterialInput` gives), without a source break; its `shaded_tint` stays their product. `EntityInput.emission` is
  `full_light: bool`. Gone: the post stage's `history`, `[material] fog` (a check error naming `[frame] fog`), and
  `frame.fog_start` and `fog_end`; the fog's fields are declared for every pack. [Moving a
  pack](#shader-api-02-experimental) says what to read instead. A pack that reads none of these is built and draws as
  before.
- 2026-11-16: API 0.2 (additions, experimental): `[sky] moon = false` leaves out Minecraft's moon, as `sun = false`
  its sun, for a sky that draws its own; and `frame.moon_phase`, the phase of the moon Horizon draws (0 full to 7
  waxing gibbous), declared only for a pack whose files name `moon_phase`, at the end of `Frame`. A pack that sets
  neither is built from the same WGSL and drawn as before.
- 2026-11-16: API 0.2 (additions, experimental): `[entity] reads` and `[sky] reads` (#16011 item 4): the entity and
  sky stages read kept resources by `[material] reads`' rules: `x` for this frame's version of a texture a
  `[[before_world]]` pass writes, `x_previous` for last frame's, and buffers, in their fragments only. The check
  refuses `x` of a texture only `[[post]]` passes write, and `writes` on either stage. An entity or sky stage without
  `reads` composes and draws as before, a test holds. The reference now says that a compute pass may call
  `storageBarrier()`.
- 2026-11-15: API 0.2 (additions, experimental): `[material] reads` (#16011 item 4): the terrain reads kept
  resources, `x` for this frame's version of a texture a `[[before_world]]` pass writes (in the same frame),
  `x_previous` for last frame's, and buffers; their declarations join the material's module at the passes'
  bindings. The check refuses `x` of a texture only `[[post]]` passes write (they run after the terrain draws),
  `writes` on `[material]`, `reads` on the other stages, and `displacement` or a `[vertex]` file reaching a kept
  resource, as both also draw the shadow map. The kept resources' frame (the versions' swap and the clears) now starts
  before the world draws in every pack that keeps them. A material without `reads` composes as before, a test holds.
- 2026-11-15: API 0.2 (addition, experimental): `[frame] fog = "pack"` turns Horizon's fog off on what the material
  and entity stages return, and gives every stage `fn vanilla_fog(position: vec3<f32>) -> f32` and the frame's
  `fog_environment` and `fog_render`, the two distances vanilla's fog takes the larger of, which `fog_start` and
  `fog_end` merge. The enchantment glint Horizon adds after `entity` fades by `vanilla_fog`. A pack without the key
  is drawn and checked as before, and `[material] fog = false` stays as it was; a manifest sets one of the two.
- 2026-11-15: API 0.2 (experimental): `frame.light_direction` is the sun by day and the moon by night also for a pack
  without a `[shadow]` stage, where it now equals the frame's `sun_direction` or `moon_direction`; it read straight up
  (0, 1, 0) at every time of day until now, so a pack that traced its shadows along it got them straight down. Packs
  with `[shadow]` see the same value as before. A fix of a value; no WGSL name changes.
- 2026-11-14: API 0.2 (**breaking**, experimental): the entity stage keeps the engine's coverage unless the pack
  declares it, with `[entity] coverage`, `"engine"` (the default) or `"pack"`. Under `"engine"` the texture's alpha
  times the layer's opacity is cut and blends, not the returned alpha, and `horizon-shader check` refuses a `discard`
  that `entity` can reach. An entity stage that cuts or fades entities itself sets `coverage = "pack"`, which keeps
  the old behaviour.
- 2026-11-14: API 0.2 (additions, experimental): under `[ray_tracing]` the entity stage gets `RayHit`, the trace
  functions, `hit_normal_map`, `hit_specular_map` and `block_pbr_maps` too, as the material stage has them, where its
  files name a trace function; an entity stage that names none is built from the same WGSL as before, a test holds.
  `[ray_tracing]` needs a `[[post]]` pass, a `[[before_world]]` pass, a `[material]` or an `[entity]` stage. The game binds the scene to the
  entities' draw in the world's colour pass.
- 2026-11-14: API 0.2 (experimental): `RAY_ENTITY` also holds the block entities at rest that the block entity cache
  keeps (on in every graphics preset: closed chests, shulker boxes, bells, decorated pots, banners), in view or not,
  so they cast traced shadows and show in reflections as the mobs do. A hit on one is an entity hit like any other.
- **2026-11-13: API 0.1 removed (breaking, #15886).** Use shader API 0.2 instead. The game, `horizon-shader` and
  the registry refuse a 0.1 pack with `needs shader API 0.1; this Horizon serves 0.2`; the game draws without it.
  [Moving a pack to 0.2](#shader-api-02-experimental) is described above; Golden Hour 2.0.0 is the moved example. The
  0.1 reference is gone, and the templates of `horizon-shader new` are 0.2 packs. API 0.2 is unchanged.
- 2026-11-15: API 0.2 (additions, experimental): compute `[[post]]` and `[[before_world]]` files trace under
  `[ray_tracing]`. One that calls a trace function gets `RayHit`, `trace`, `trace_any`, `trace_layers`,
  `trace_any_layers`, `RAY_SOLID`, `RAY_TRANSLUCENT`, `hit_normal_map`, `hit_specular_map` and `block_pbr_maps`, as
  a post pass does; one that calls none, and every pack without the key, composes as before. A `[[before_world]]`
  pass traces this frame's scene. `[ray_tracing]` also takes a `[[before_world]]` pass as what traces. The game runs
  kept resources and compute passes beside `[ray_tracing]`.
- 2026-11-15: API 0.2 (experimental): the game runs kept resources, compute `[[post]]` entries and
  `[[before_world]]` passes (#16011 item 4), which it refused until now. The API is unchanged.
- 2026-11-15: API 0.2 (additions, experimental): fixed-size kept textures (`[[resource]]` with a `size`) may take
  32 MiB together, both versions counted, as much as kept buffers; it was 1 MiB, one 256×256 `rgba16float` texture.
  A camera-centred trail or height map, a light cache or a lookup table can now be a texture rather than a buffer
  indexed by hand: a 1024×1024 `rgba16float` one takes 16 MiB. The device still refuses a side longer than its
  largest texture when the pack loads. Every pack the old budget took passes; no WGSL name changes, so every pack
  builds from the same WGSL as before.
- 2026-11-15: API 0.2 (additions, experimental): post targets are counted by memory. `[[post]] output`s and
  R-relative kept textures together may take 6 render-size `rgba16float` textures, an `output` its `scale`² (1, 0.25
  or 0.0625), an R-relative kept texture 2 as before, with at most 16 `output`s; it was 4 targets, an `output` 1. Two
  kept histories now leave room for a half- and quarter-size bloom pyramid and a full-size target. Every pack the
  count of 4 took passes; no WGSL name changes, so every pack builds from the same WGSL as before.
- 2026-11-14: API 0.2 (additions, experimental): `[motion]`: the post stage of a pack that sets it gets the motion
  guide, `scene_motion` (binding 14), `fn motion_at(texel: vec2<i32>) -> MotionData` and the `MOTION_CAMERA`,
  `MOTION_OBJECT`, `MOTION_NEW` and `MOTION_NO_HISTORY` kinds: how each pixel's surface moved since last frame, for
  temporal passes. `horizon-shader check` takes it; the game refuses a pack with `[motion]` until it draws the guide.
  A pack without the key is built from the same WGSL as before, a test holds; API 0.1 is unchanged.
- 2026-11-14: API 0.2 (experimental): `RAY_ENTITY` also holds the entities within the scene's reach that the camera
  doesn't draw (behind or beside it, or hidden behind terrain), so they cast traced shadows and show in reflections,
  and turning the camera doesn't change the layer. Block entities out of view are not in it yet.
- 2026-11-14: API 0.2 (additions, experimental): under `[ray_tracing]` the scene holds the entities the camera draws in
  a third layer, only for a pack whose files name its constant, `RAY_ENTITY` (outside a comment; dead code counts).
  Such a pack's `trace_layers` and `trace_any_layers` take it, its `RayHit` gains `entity`, and on an entity hit
  `hit_normal_map` and `hit_specular_map` give their defaults; a ray stops where vanilla's entity alpha test keeps the
  pixel. `trace` and `trace_any` keep reading solid terrain alone. The check refuses a pack's own `RAY_ENTITY` or post
  `output` by that name there, and a `displacement` or `vertex` that reaches the layer. Packs that don't name it are
  built from the same WGSL as before, a test holds.
- 2026-11-13: API 0.2 (change, experimental): the game draws entities and block entities through the `[entity]`
  stage (`EntityInput.kind` 0 and 1) instead of refusing a pack that has it, with the stage's shadow maps and coloured
  lights, under either `[frame] blend`. Dropped and framed items, particles and the first-person hand keep Horizon's
  lighting; the reference lists them, and says where `shade` is still 1 with vanilla's shade in `tint`. The stage's
  list of names is held from now on, like the other stages'. No name or field was added. A pack without `[entity]` is
  unchanged.
- 2026-11-13: API 0.2 (additions, experimental, not run yet): `[[before_world]]` (#16011 item 4): compute passes
  once a frame before the world draws, with the keys of a compute `[[post]]` entry, at most 4. Their prelude has the
  frame, the samplers and the shadow maps. Their invocations count toward the 2^26 a frame with the compute
  `[[post]]` entries'. The game refuses a pack with one until a later Horizon runs it.
- 2026-11-13: API 0.2 (additions, experimental, not run yet): compute passes (#16011 item 4). `[[post]]`
  entries with `compute = true` are dispatches in the chain, with `dispatch` (`[x, y, z]` cells or `"pixels"`),
  `workgroup`, `reads` and `writes`, at most 8; an ordinary pass lists the kept resources it `reads`. A compute file
  defines `fn compute(input: ComputeInput)`, and Horizon adds the `@compute` entry with the pass's workgroup size,
  every invocation running and `in_bounds` false past the dispatch. Each pass's prelude declares only the resources it
  lists, at group 3 from binding 64. `horizon-shader check` builds compute files as it builds post passes, refuses a
  file that uses a resource its pass doesn't list, and refuses sampling or gathering an `r32float` or `rgba32float`
  texture (`textureLoad` only). Compute work is capped at 2^25 invocations a dispatch and 2^26 a frame over every
  compute pass, counted as whole workgroups, a `"pixels"` dispatch as 3840×2160. Compute files don't get `trace` yet, and `[material]` can't read kept resources yet:
  both come in later steps. The game refuses a pack with a compute pass until a later Horizon runs it. Packs without
  them are built from the same WGSL as before, a test holds.
- 2026-11-13: API 0.2 (additions, experimental, not run yet): kept resources (#16011 item 4). `[[resource]]`
  declares a buffer (`buffer` bytes of an `element`: `u32`, `atomic<u32>`, `f32`, `vec4<u32>` or `vec4<f32>`) or a
  texture (`format`: `rgba16float`, `r32float`, `rgba32float` or `rgba32uint`, the last read as `texture_2d<u32>` and
  written by compute passes only, never an `output`; a fixed `size` or a `scale` of the render size) a
  pack keeps between frames, `keep = "view"` or `"world"`, the latter fixed in size and with `[kept] reach`. A
  `[[post]] output` may name a kept texture; an option may say what it `resets`. `horizon-shader check` takes them,
  with their names, counts and memory checked (at most 8 resources, 32 MiB of buffers, 1 MiB of fixed textures, and
  R-relative textures two each of the 4 post targets); the game refuses a pack that declares one until a later
  Horizon runs them. Compute passes and the WGSL that reads the resources come next.
- 2026-11-13: API 0.2 (additions, experimental): under `[ray_tracing]` the scene holds translucent terrain (water,
  stained glass, ice) in a second layer. Where `trace` is, the prelude gets
  `fn trace_layers(origin, direction, max_distance, layers) -> RayHit`, `fn trace_any_layers(...) -> bool` and the
  constants `RAY_SOLID` and `RAY_TRANSLUCENT` to name the layers with; `trace` and `trace_any` keep reading solid
  terrain alone, so a picture made with them doesn't change. A hit in the translucent layer has `translucent` true
  and `fluid` 1 on water; a ray stops there at any texel but a clear one (alpha below 0.01), as the translucent pass
  draws. The check refuses a pack's own function, constant or post `output` by the four names there, and a
  `displacement` or `vertex` that reaches the new functions, as `trace`'s. Packs without `[ray_tracing]` are built
  from the same WGSL as before, a test holds.
- 2026-11-13: API 0.2 (**breaking**, experimental): the material stage keeps the engine's coverage unless the pack
  declares it, with `[material] coverage`, `"engine"` (the default) or `"pack"`. Under `"engine"` solid and cutout
  terrain's alpha test reads the texture's alpha, not the returned one, translucent terrain is cut on the texture's
  alpha and blends by the returned alpha, and `horizon-shader check` refuses a `discard` that `material` can reach,
  through its helpers too. A 0.2 material that cuts its own holes sets `coverage = "pack"`, which keeps the old
  behaviour. API 0.1 is unchanged, and refuses the key.
- 2026-11-13: API 0.2 (fix, experimental): `MaterialInput.tangent.xyz` now points where `uv.x` grows, as the
  reference says; it pointed the other way, so a normal map turned into world axes by the reference's rule had both
  in-plane components negated. `w` is unchanged. A 0.2 pack that negated the tangent to make up for it must stop.
  API 0.1 keeps the old direction: its WGSL is frozen.
- 2026-11-13: API 0.2 (additions, experimental): under `[ray_tracing]` `RayHit` gains `emission`, `fluid`,
  `translucent` (false for every hit: the scene holds no translucent terrain yet) and `tangent`, as `MaterialInput` has
  them, and `horizon_sprite`, Horizon's own. Where `trace` is, the prelude gets `hit_normal_map(hit)` and
  `hit_specular_map(hit)`, the resource packs' LabPBR maps at a hit, and a traced post stage gets `block_pbr_maps()`;
  the check refuses a pack's own function or post `output` by those names there, as `trace`'s. Packs without
  `[ray_tracing]` are built from the same WGSL as before, a test holds.
- 2026-11-13: API 0.2 (additions, experimental): under `[ray_tracing]` the material stage gets `RayHit`, `trace` and
  `trace_any` too, the post stage's own, where its files name either function; a material stage that names neither is
  built from the same WGSL as before, a test holds. `[ray_tracing]` needs a `[[post]]` pass or a `[material]` stage.
  `horizon-shader check` builds such a material stage both ways and refuses a pack whose `displacement` or `vertex`
  (both run in vertex shaders) reaches `trace` or `trace_any`.
- 2026-11-12: API 0.2 (additions, experimental): `[ray_tracing]`: the post stage of a pack that sets it gets
  `fn trace(origin, direction, max_distance) -> RayHit` and `fn trace_any(...) -> bool`, which read the terrain around
  the camera where the game traces rays (`HORIZON_RAY_TRACING=1` on a GPU with ray queries) and miss where it doesn't,
  and its `Frame` gets `has_ray_tracing` and `ray_distance`, in what was a gap before `luminance`. `horizon-shader
  check` builds such a post stage both ways and refuses a pack that names a ray query itself. `[[tags]]` and
  `[[materials]]` need no `[material]` stage in such a pack: `RayHit.tags` and `RayHit.material` read them. A pack
  without the key is built from the same WGSL as before, a test holds; API 0.1 is unchanged.
- 2026-11-10: API 0.2 (additions, experimental): the `[entity]` stage, `fn entity(input: EntityInput) -> Surface`,
  for entities, block entities, items and particles, with the material stage's shadow maps and coloured lights. The
  reference gives vanilla's own as the stage's function. `horizon-shader check` takes it; the game refuses a pack
  that has it until it draws the stage. `[shadow]`, `[[lights]]` and `[[particle_lights]]` take `[entity]` as the
  stage that reads them. A pack without `[entity]` is unchanged, and so is API 0.1.
- 2026-11-10: API 0.2 (additions, experimental): `[frame] primaries`, `"bt709"` (the default) or `"bt2020"`, and
  `Frame.primaries` and `luminance` after `black_level`. `horizon-shader check` takes `"bt2020"` with
  `blend = "linear"` only, and the game refuses it for now. The reference's "Room to grow" gains the rule for new
  names: a later release adds a name to a stage's prelude only under a manifest key the pack sets or in a new stage,
  and a test holds each prelude to its list of names. API 0.1 is unchanged: the uploaded `Frame` buffer grows by 16
  bytes after the fields 0.1 declares.
- 2026-11-13: API 0.2 (change, experimental): the game draws 0.2 packs without `HORIZON_HDR_FRAME=float`; the
  switch is gone, and setting it does nothing. HDR is offered only where the device draws the float frame and keeps
  the HUD on a layer of its own. API 0.1 is unchanged: with HDR on, a 0.1 pack keeps the frame it had.
- 2026-11-09: API 0.2 (change, experimental): the game draws `[frame] blend = "linear"` packs instead of refusing
  them: the frame holds linear light, so see-through draws blend as light does, and a stage sees the same values
  as under `"gamma"`. API 0.1 is unchanged.
- 2026-11-08: API 0.2 (change, experimental): with `HORIZON_HDR_FRAME=float` and HDR on, where the device keeps the
  HUD on a layer of its own, a 0.2 pack is shown in HDR: `Frame`'s display fields are the display's, its `[tonemap]`
  or else Horizon's no-pack curve maps the light once, the HUD is laid over it as without a pack, and F2 writes the
  same SDR screenshot and `-hdr.png` as without one. With HDR off or no HUD layer the fields stay SDR's and the
  picture ends on an 8-bit frame before the camera overlays and the HUD. The reference says Horizon lifts the shadows
  onto `black_level` after `[tonemap]`. API 0.1 is unchanged.
- 2026-11-08: API 0.2 (change, experimental): `horizon-shader check` refuses a 0.2 pack that constructs `Frame`, a
  stage input (`PostInput(...)`) or `SurfaceData`, which may gain fields; reading and passing them along are
  unchanged, and `Surface` is still constructed. The reference says `[tonemap]` runs once per pixel per output. API
  0.1 is unchanged.
- 2026-11-08: API 0.2 (fix, experimental): the world a post pass reads holds coverage in its alpha, as the
  reference says, instead of Horizon's light-source marks. API 0.1 is unchanged.
- 2026-11-07: API 0.2 (change, experimental): with `HORIZON_HDR_FRAME=float`, a 0.2 pack picked or dropped gets its
  frame at once instead of at the next start. API 0.1 is unchanged.
- 2026-11-05: API 0.2 (change, experimental): the game draws 0.2 packs with `HORIZON_HDR_FRAME=float` set, on a
  float frame where the device can; `[frame] blend = "linear"` is still refused. API 0.1 is unchanged.
- 2026-11-05: API 0.2 (new line, experimental): linear light, `Frame`'s display fields, `[tonemap]` and
  `[frame] blend`, with its own reference. `horizon-shader` checks and packs it; the game and the registry refuse it
  for now. API 0.1 is unchanged: the uploaded `Frame` buffer grows by 32 bytes after the fields 0.1 declares.
- 2026-11-04: API 0.1 (change, experimental): the post stage's `scene_surface` is `texture_2d<u32>`, the bits of
  the stored floats (RGBA32F is not renderable on OpenGL). Read it through `surface_at`, or
  `bitcast<vec4<f32>>(textureLoad(scene_surface, p, 0))`; a `textureLoad` as `vec4<f32>` no longer validates.
- 2026-11-03: API 0.1 (no change to packs): float and int `[[options]]` are sliders on the options page, on their
  `step`; the value is saved, and the pack rebuilt, when the slider is let go.
- 2026-11-03: API 0.1 (additions): `[shadow] option`, `resolution_option` and `distance_option`: a pack's
  options can turn its shadow map off (no map, no shadow pass, `has_shadow` 0) and pick its size, so
  one pack offers its own quality levels. The options sizing the map need no `override`.
- 2026-11-03: API 0.1 (additions): with `[shadow]`, `[displacement]`'s grid casts into the shadow map in
  the flat faces' place, so the relief shadows itself.
- 2026-11-03: API 0.1 (additions): `[displacement]` draws: near the camera the faces with LabPBR relief are a
  grid moved by `displacement`, and `MaterialInput.displaced` says how much of it a point has.
- 2026-11-03: API 0.1 (additions): the manifest's `[displacement]`, the material stage's
  `fn displacement(input: DisplacementInput) -> f32` and `MaterialInput.displaced`.
- 2026-11-02: API 0.1 (additions): with dynamic lights on, held and dropped items light
  `MaterialInput.colored_light` in their block's `[[lights]]` colour.
- 2026-11-02: API 0.1 (additions): `[[particle_lights]]` and `MaterialInput.colored_light`.
- 2026-11-01: API 0.1 (additions): `[[materials]]` and `MaterialInput.material`, an id by sprite,
  and `[shadow] solid_materials`.
- 2026-11-01: API 0.1 (additions): entities cast into `shadow_map`, the player's own model in first person too, and the round
  blob under entities is left out in the Overworld while a pack draws a shadow map, so under a
  roof they have no shadow but what the pack gives them. Only entities the camera's culling keeps
  cast: one off screen or behind a wall leaves the map, and its shadow with it.
- 2026-11-01: API 0.1 (additions): `[sky] clouds`, `sun` and `stars`: a sky can replace Minecraft's.
- 2026-11-01: API 0.1 (additions): `[[pages]]`, the layout of a pack's options page.
- 2026-11-01: API 0.1 (additions): the `[weather]` stage
  (`fn weather(input: WeatherInput) -> vec4<f32>`) colours rain and snow streaks.
- 2026-11-01: API 0.1 (additions): `[[textures]]`, PNGs bound for every stage.
- 2026-11-01: API 0.1 (additions): `[[lights]]` and the material stage's `block_light_color`.
- 2026-10-31: API 0.1 (additions): translucent terrain in the shadow pass: `shadow_map_translucent`
  and `shadow_color`, so a pack can tint the light that passes through water and stained glass.
- 2026-10-31: API 0.1 (additions): `Frame.mods`, eight `vec4<f32>` a native mod hands the pack it bundles each
  frame (`native_shader_params` in docs/modding/src/how-to/native-mods.md), all 0 when no mod sets them.
- 2026-10-31: API 0.1 (additions): `[shadow]`: the engine draws the solid terrain the light sees
  into a distorted depth map each frame, which the material and post stages read as `shadow_map`
  with `shadow_sampler` and the prelude's `shadow_position`; the frame's `light_direction`,
  `has_shadow`, `shadow_view_proj`, `shadow_distance`, `shadow_distortion`, `shadow_resolution`
  and `shadow_center_texel`.
- 2026-10-30: API 0.1 (additions): the manifest's `[reflection] option`, which draws the water
  mirror only while that option is on, and the mirror's own eye in facing culling.
- 2026-10-30: API 0.1 (additions): the material stage's `reflection` and
  `reflection_sampler`, the world mirrored about the water plane around the camera, drawn
  only for a pack whose material reads it; `Frame.water_plane`, `has_reflection` and
  `reflection_resolution`.
- 2026-10-30: API 0.1 (additions): `MaterialInput.face`, `fluid`, `emission`, `normal` and
  `tangent`: which fluid and face a point is on, how strongly its block shines, and the
  surface's frame for normal maps and lighting.
- 2026-10-30: API 0.1 (additions): the post stage's `history`, last frame's input to the last
  pass, so a temporal pass second to last reads its own previous output (TAA, denoising).
- 2026-10-30: API 0.1 (additions): `Frame.previous_view_projection`, `camera_motion` and
  `delta_time` for temporal passes (reprojection, motion blur); `eye_light_smooth`, `in_water`
  and `in_lava`, eased so exposure and underwater fog fade instead of stepping.
- 2026-10-30: sprite tags (`[[tags]]`, `MaterialInput.tags`) and the frame's `precipitation`, `temperature`,
  `downfall` and `wetness`.
- 2026-10-30: API 0.1 (additions): the material stage's `MaterialInput.screen` and its
  `opaque_depth` and `opaque_color`, the world as it was before translucent terrain drew, so
  water and glass can see what lies behind them (depth under water, refraction).
- 2026-10-26: the material stage in the game: terrain's surfaces through the pack's `material`.
- 2026-10-26: the sky stage in the game: the pack's `sky` gets vanilla's colour along each ray.
- 2026-10-26: the post stage in the game (`HORIZON_SHADER_PACK`, hot reload with the last good pack kept).
- 2026-10-25: `horizon-shader` (`new`, `check`, `pack`), three templates, the example pack and the guide.
- 2026-10-25: the check (naga validation, signatures, options, budgets, SPIR-V/Metal/HLSL translation).
- 2026-10-25: the stages of API 0.1 (sky, material, post), their inputs and the generated reference.
- 2026-10-25: the pack format, schema 1: `horizon-shaders.toml` and the `.hshader` package.
- 2026-10-24: the earlier shader pack code was removed; this API is designed from scratch.
- 2026-11-01: API 0.1 (additions): a stage's `files`.
- 2026-11-01: API 0.1 (additions): `[material] fog`.
- 2026-11-01: API 0.1 (additions): the material stage reads the resource packs' LabPBR maps (`_n`, `_s`): `block_pbr_maps`, `block_normal_map`, `block_specular_map`, their `_level` forms and `block_pbr_size`. The maps load only while a native pack is picked: without one they cost nothing, and the first pick reloads the resources once.
- 2026-11-01: API 0.1 (additions): `[[post]] output` and `scale`, targets of a pack's own at the world's size, half or a quarter of it.
- 2026-11-01: API 0.1 (additions): the material stage's `block_texture`, `block_texture_level`, `block_texture_size` and `block_texture_lod`, the surface's own sprite anywhere on it. The LabPBR `_level` functions now count the block texture's mip levels, the same footprint where a map is smaller.
- 2026-11-01: API 0.1 (additions): the material stage's `set_surface` and the post stage's `surface_at` and `scene_surface`: a normal, a smoothness and a value of the pack's own per pixel of solid terrain. Only a material stage that calls `set_surface` pays for the target.
- 2026-11-01: API 0.1 (additions): `[[materials]] blocks`, ids by block, and `translucent`, moving an id's sprites into the translucent pass. `sprites` may be left out when `blocks` is there.
- 2026-11-01: API 0.1 (additions): the `[vertex]` stage, `fn vertex(input: VertexInput) -> vec3<f32>`: waving plants and rolling water, in the world and the shadow map.
