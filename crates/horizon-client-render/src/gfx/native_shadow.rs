//! The shadow map of Horizon's own shader packs (`[shadow]`, docs/shaders.md): each frame the
//! solid terrain and entities the light (the sun by day, the moon by night) sees are drawn into a square depth
//! map, which the material and post stages read as `shadow_map`; translucent terrain goes over a
//! copy of it, `shadow_map_translucent`, with its colour in `shadow_color`. The shadow camera is the one
//! `shaders/` packs use (`pack_uniforms::shadow_camera`), so the renderer's shadow visibility and
//! draw lists (`ShadowView`) serve both; the map's texels are distorted toward the camera as the
//! prelude's `shadow_position` undoes.

use horizon_shader_api::{Frame as FrameInputs, manifest::Shadow as Settings, stages::GROUP};
use horizon_shaders::Shadow;

use super::external::ShadowDraws;
use super::native_material::TerrainShape;
use super::wgsl_prefix::{TERRAIN, prefixed, section};

const PREFIX: &str = "horizon_terrain_";

/// The shadow pass's entries: terrain's vertices through the shadow camera, distorted, and the
/// cutout test (leaves' and plants' holes let the light through).
const ENTRIES: &str = "
struct HorizonShadowOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) layer: u32,
    @location(2) tint: vec3<f32>,
    @location(3) @interpolate(flat) fluid: u32,
    // The point on the flat face, camera-relative (`[displacement]`'s grid takes it over near
    // the camera).
    @location(4) base: vec3<f32>,
    // Where it is drawn, camera-relative, and its block and sky light, 0..1 (`[shadow] stage`).
    @location(5) world: vec3<f32>,
    @location(6) light: vec2<f32>,
}
// `color` is the vertex colour: the tint, and the fluid flag in its alpha's bit 3 (mesher.rs's
// `FLUID_BIT`, clear on a fluid). What the light passes through is that colour, whether or not the
// sections carry their quads' looks: a pack's `shadow_color` doesn't depend on its other inputs.
fn horizon_shadow_vertex(pos: vec3<f32>, uv: vec2<f32>, layer: u32, color: vec4<f32>)
    -> HorizonShadowOut {
    let clip = frame.shadow_view_proj * vec4(pos, 1.0);
    let xy = shadow_distort(clip.xy);
    var out: HorizonShadowOut;
    out.clip = vec4(xy, clamp(clip.z, 0.0, 1.0), 1.0);
    out.uv = uv;
    out.layer = layer;
    out.tint = color.rgb;
    out.fluid = u32((u32(round(color.a * 255.0)) & 8u) == 0u);
    out.base = pos;
    out.world = pos;
    out.light = vec2(0.0);
    return out;
}
// `light`: sky, block, 16 per level, as the material pass's.
fn horizon_shadow_light(light: vec2<f32>) -> vec2<f32> {
    return min(light.yx / 240.0, vec2(1.0));
}
// `slot`: the corner's in the arena page, whose look is its quad's; `corner` its index there.
fn horizon_shadow_terrain(c: HorizonCorner, origin: vec4<f32>, slot: u32, corner: u32)
    -> HorizonShadowOut {
    let atlas = horizon_terrain_terrain_uv(c.uv, origin.w);
    let look = horizon_look(slot);
    let pos = horizon_material_displace(c.position + origin.xyz, atlas, c.layer, c.color, c.light,
        look, horizon_look_ao(look, corner));
    var out = horizon_shadow_vertex(pos, atlas, c.layer, c.color);
    out.light = horizon_shadow_light(vec2<f32>(c.light));
    return out;
}
@vertex fn horizon_shadow_vs(@builtin(vertex_index) vertex: u32,
    @location(0) position: vec3<f32>, @location(1) uv: vec2<u32>,
    @location(2) layer: u32, @location(3) color: vec4<f32>, @location(4) light: vec2<u32>,
    @location(5) origin: vec4<f32>) -> HorizonShadowOut {
    return horizon_shadow_terrain(HorizonCorner(position, uv, layer, color, light), origin, vertex,
        vertex & 3u);
}
@vertex fn horizon_shadow_vs_flat(
    @builtin(vertex_index) index: u32,
    @location(0) position: vec3<f32>, @location(1) uv: vec2<u32>, @location(2) layer: u32,
    @location(3) color: vec4<f32>, @location(4) light: vec2<u32>
) -> HorizonShadowOut {
    let origin = horizon_terrain_slot_origins[horizon_terrain_block_slots[index >> 6u]];
    return horizon_shadow_terrain(HorizonCorner(position, uv, layer, color, light), origin, index,
        index & 3u);
}
// Solid draws reading the arena page (`SECTION_CORNER`), in either layout of the solid quads.
@vertex fn horizon_shadow_vs_section(@builtin(vertex_index) vertex: u32,
    @location(5) origin: vec4<f32>) -> HorizonShadowOut {
    let s = horizon_terrain_section_corner(vertex);
    return horizon_shadow_terrain(horizon_terrain_corner_inputs(s.c), origin, s.slot, vertex & 3u);
}
@vertex fn horizon_shadow_vs_section_flat(@builtin(vertex_index) vertex: u32) -> HorizonShadowOut {
    let s = horizon_terrain_section_corner(vertex);
    let origin = horizon_corner_origin(s);
    return horizon_shadow_terrain(horizon_terrain_corner_inputs(s.c), origin, s.slot, vertex & 3u);
}
@fragment fn horizon_shadow_fs(in: HorizonShadowOut) {
    if horizon_shadow_taken(in.base, in.layer) { discard; }
    horizon_shadow_cutout(in);
}
fn horizon_shadow_cutout(in: HorizonShadowOut) {
    // Bit 15 of the layer marks opaque leaves (forceOpaque): no alpha cutout.
    let alpha = horizon_terrain_sprite(in.uv, in.layer & 0x7fffu).a;
    if alpha < 0.5 && (in.layer & 0x8000u) == 0u && !horizon_shadow_solid(in.layer & 0x7fffu) { discard; }
}
// Translucent terrain: its colour where it is the nearest thing the light passes through;
// alpha 1 marks a fluid, other surfaces keep their alpha below it.
@fragment fn horizon_shadow_fs_translucent(in: HorizonShadowOut) -> @location(0) vec4<f32> {
    return horizon_shadow_translucent(in);
}
fn horizon_shadow_translucent(in: HorizonShadowOut) -> vec4<f32> {
    let color = horizon_terrain_sprite(in.uv, in.layer & 0x7fffu);
    if color.a < 0.01 { discard; }
    return vec4(horizon_line_in(color.rgb * in.tint), select(min(color.a, 0.99), 1.0, in.fluid != 0u));
}
";

/// The entity draw of the shadow pass: the renderer's opaque entity quads (`EntityBatch`'s first
/// material) through the shadow camera, with their texture's cutout. The sky's bodies, clouds,
/// beacon beams and breaking cracks share that buffer but are unlit (entity.wgsl's overlays) and
/// cast nothing. A quad's layer holds the overlay in its low 16 bits.
const ENTITY_ENTRIES: &str = "
@group(0) @binding(1) var horizon_atlas: texture_2d<f32>;
@group(0) @binding(2) var horizon_atlas_sampler: sampler;
struct HorizonEntityShadowOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) alpha: f32,
    // Camera-relative, and the vertex colour (`[shadow] stage`).
    @location(2) world: vec3<f32>,
    @location(3) tint: vec3<f32>,
}
@vertex fn horizon_entity_shadow_vs(@location(0) position: vec3<f32>,
    @location(1) uv: vec2<f32>, @location(2) layer: u32, @location(3) color: vec4<f32>)
    -> HorizonEntityShadowOut {
    let clip = frame.shadow_view_proj * vec4(position, 1.0);
    let xy = shadow_distort(clip.xy);
    let overlay = layer & 0xffffu;
    // As entity.wgsl's `unlit`.
    let unlit = overlay == 2u || overlay == 4u || overlay == 6u
        || (overlay >= 9u && overlay <= 12u);
    var out: HorizonEntityShadowOut;
    // Unlit geometry lands outside the clip volume.
    out.clip = select(vec4(xy, clamp(clip.z, 0.0, 1.0), 1.0), vec4(2.0, 2.0, 2.0, 1.0), unlit);
    out.uv = uv;
    out.alpha = color.a;
    out.world = position;
    out.tint = color.rgb;
    return out;
}
@fragment fn horizon_entity_shadow_fs(in: HorizonEntityShadowOut) {
    let alpha = textureSampleLevel(horizon_atlas, horizon_atlas_sampler, in.uv, 0.0).a;
    if alpha * in.alpha < 0.5 { discard; }
}
";

/// What a pack's `[shadow] stage` adds to both shadow modules: the normal on the light's side.
const STAGE_COMMON: &str = "
fn horizon_shadow_normal(p: vec3<f32>) -> vec3<f32> {
    let n = normalize(cross(dpdx(p), dpdy(p)));
    return select(n, -n, dot(n, frame.light_direction) < 0.0);
}
";

/// The fragment output `name` of a pass with targets of its own (`own`, each a `vec4<f32>`
/// value of that name) and then `data` targets of `[shadow] data`, and the statement returning it:
/// the first data target holds `d0` (what `shadow` returned), the second `horizon_shadow_data1`.
fn stage_output(name: &str, own: &[&str], data: usize) -> (String, String) {
    let mut fields: Vec<String> = own.iter().map(|o| format!("{o}: vec4<f32>")).collect();
    let mut values: Vec<String> = own.iter().map(|o| (*o).to_owned()).collect();
    for (i, value) in ["d0", "horizon_shadow_data1"].iter().take(data).enumerate() {
        fields.push(format!("d{i}: vec4<f32>"));
        values.push((*value).to_owned());
    }
    if fields.is_empty() {
        return (String::new(), String::new());
    }
    let declared = fields
        .iter()
        .enumerate()
        .map(|(i, f)| format!("    @location({i}) {f},\n"))
        .collect::<String>();
    (
        format!("struct {name} {{\n{declared}}}\n"),
        format!("return {name}({});", values.join(", ")),
    )
}

/// The terrain's entry points under `[shadow] stage`, writing `data` targets: the solid pass's,
/// the translucent's (its colour first) and, with `grid`, `[displacement]`'s. Each calls the
/// pack's `shadow` where Horizon's cutout keeps the texel.
fn stage_entries(data: usize, grid: bool) -> String {
    let (solid_struct, solid_return) = stage_output("HorizonShadowData", &[], data);
    let (glass_struct, glass_return) = stage_output("HorizonShadowGlass", &["color"], data);
    let arrow = if data == 0 {
        ""
    } else {
        " -> HorizonShadowData"
    };
    let solid_end = if data == 0 {
        "_ = d0;".to_owned()
    } else {
        solid_return.clone()
    };
    let mut out = format!(
        "{STAGE_COMMON}{solid_struct}{glass_struct}
fn horizon_shadow_call(in: HorizonShadowOut, kind: u32) -> vec4<f32> {{
    let texture = horizon_terrain_sprite(in.uv, in.layer & 0x7fffu);
    let color = vec4(horizon_line_in(texture.rgb * in.tint), texture.a);
    horizon_shadow_data1 = vec4<f32>(0.0);
    return shadow(ShadowInput(in.world, horizon_shadow_normal(in.world), color, in.light,
        horizon_sprite_material(in.layer & 0x7fffu), kind));
}}
@fragment fn horizon_shadow_fs_stage(in: HorizonShadowOut){arrow} {{
    if horizon_shadow_taken(in.base, in.layer) {{ discard; }}
    horizon_shadow_cutout(in);
    let d0 = horizon_shadow_call(in, 0u);
    {solid_end}
}}
@fragment fn horizon_shadow_fs_translucent_stage(in: HorizonShadowOut) -> HorizonShadowGlass {{
    let color = horizon_shadow_translucent(in);
    let d0 = horizon_shadow_call(in, select(1u, 2u, in.fluid != 0u));
    {glass_return}
}}
"
    );
    if grid {
        out += &format!(
            "@fragment fn horizon_shadow_fs_displaced_stage(in: HorizonShadowOut){arrow} {{
    if length(in.base) >= horizon_displace_distance + 0.05 {{ discard; }}
    horizon_shadow_cutout(in);
    let d0 = horizon_shadow_call(in, 0u);
    {solid_end}
}}
"
        );
    }
    out
}

/// The entities' entry point under `[shadow] stage`, writing `data` targets.
fn entity_stage_entries(data: usize) -> String {
    let (data_struct, data_return) = stage_output("HorizonShadowData", &[], data);
    let arrow = if data == 0 {
        ""
    } else {
        " -> HorizonShadowData"
    };
    let end = if data == 0 {
        "_ = d0;".to_owned()
    } else {
        data_return
    };
    format!(
        "{STAGE_COMMON}{data_struct}
@fragment fn horizon_entity_shadow_fs_stage(in: HorizonEntityShadowOut){arrow} {{
    let texture = textureSampleLevel(horizon_atlas, horizon_atlas_sampler, in.uv, 0.0);
    if texture.a * in.alpha < 0.5 {{ discard; }}
    let color = vec4(horizon_decode(texture.rgb * in.tint), texture.a);
    horizon_shadow_data1 = vec4<f32>(0.0);
    let d0 = shadow(ShadowInput(in.world, horizon_shadow_normal(in.world), color, vec2<f32>(0.0),
        0u, 3u));
    {end}
}}
"
    )
}

/// No `[displacement]` grid: the flat terrain casts everywhere.
const UNTAKEN: &str = "
fn horizon_shadow_taken(base: vec3<f32>, layer: u32) -> bool {
    return false;
}
";

/// `[displacement]`'s grid in the shadow map (gfx/displace.rs), cast in the flat quads' place.
/// The height maps join the pass's frame group.
const GRID_ENTRIES: &str = "
@group(3) @binding(12) var horizon_pbr_normals: texture_2d_array<f32>;
fn horizon_shadow_taken(base: vec3<f32>, layer: u32) -> bool {
    return length(base) < horizon_displace_distance - 0.05 && horizon_displaced_layer(layer);
}
@vertex fn horizon_shadow_vs_displaced(@builtin(vertex_index) v: u32,
    @builtin(instance_index) instance: u32) -> HorizonShadowOut {
    let p = horizon_displace_point(v, instance);
    var out = horizon_shadow_vertex(p.position, p.uv, p.layer, p.color);
    out.base = p.base;
    out.light = horizon_shadow_light(p.light);
    return out;
}
@fragment fn horizon_shadow_fs_displaced(in: HorizonShadowOut) {
    if length(in.base) >= horizon_displace_distance + 0.05 { discard; }
    horizon_shadow_cutout(in);
}
";

/// What the shadow pass's grid is built from: `[displacement]`'s values, the material stage
/// (whose module holds `displacement` and the vertex stage), group 1's layout and the height
/// maps.
pub struct ShadowGrid<'a> {
    pub distance: f32,
    pub cells: u32,
    pub steps: bool,
    pub material: &'a horizon_shader_api::check::CheckedStage,
    pub layout: &'a wgpu::BindGroupLayout,
    pub normals: &'a wgpu::TextureView,
}

/// `shadow_color`'s format: it holds linear light, which 8 bits would band.
const SHADOW_COLOR: wgpu::TextureFormat = super::native_post::INTERMEDIATE;

/// The shader pack's shadow camera for `settings`: orthographic over `distance` each side,
/// staying put while the camera walks a `SNAP`-block cell. The map is distorted about its
/// centre, so a centre that moves with the camera, even by a texel, resamples every shadow but
/// the nearest each frame and they shimmer; a still one maps the world to the same texels until
/// the next cell. Its depth starts 356 blocks toward the light (256 further than `shaders/`
/// packs' default), so the ground over a deep cave still casts its shadow, and ends past the
/// build height and the slant across the map below the camera.
pub fn camera(settings: &Settings) -> Shadow {
    Shadow {
        resolution: settings.resolution,
        distance: settings.distance,
        render_mul: 1.0,
        interval: SNAP,
        euclidean_snap: true,
        near: Some(-356.0),
        far: Some(2.0 * settings.distance + 384.0),
        ..Shadow::default()
    }
}

/// `settings` with the resolution `device` can make.
pub fn fitted(device: &wgpu::Device, settings: &Settings) -> Settings {
    Settings {
        resolution: settings
            .resolution
            .min(device.limits().max_texture_dimension_2d),
        ..settings.clone()
    }
}

/// The cell the shadow camera keeps to, in blocks along the world's axes: the player stays
/// within 7 blocks of the centre (half the cell on each axis), where the map is still over
/// three times as fine as at its edge.
const SNAP: f32 = 8.0;

/// The ground one shadow texel covers right under the camera, in blocks: a 32nd, half a texture
/// pixel, so shadow edges near the player stay as sharp as the blocks casting them.
const CENTRE_TEXEL: f32 = 1.0 / 32.0;

/// How strongly the map is distorted toward its centre (`Frame::shadow_distortion`).
/// `xy / (|xy| k + 1 - k)` magnifies the centre by 1 / (1 - k); an undistorted texel covers
/// 2 distance / resolution blocks, so k is what brings that down to `CENTRE_TEXEL`. None when
/// the map is already that fine; at most 0.95, past which the edge of the map gets too few texels.
pub fn distortion(distance: f32, resolution: u32) -> f32 {
    let texel = 2.0 * distance / resolution.max(1) as f32;
    (1.0 - CENTRE_TEXEL / texel).clamp(0.0, 0.95)
}

/// The shadow map: a square depth map of the pack's resolution, or a 1×1 one (cleared to "far",
/// so everything is lit) for a pack without `[shadow]`; the same with translucent terrain drawn
/// in, and that terrain's colour.
pub struct ShadowMap {
    depth: wgpu::Texture,
    /// The solid terrain's map alone, kept for the Shadow Cache: entities draw over a copy.
    terrain: wgpu::Texture,
    /// What `terrain` was drawn for (`ShadowKey`); none when it holds nothing to reuse.
    cached: Option<ShadowKey>,
    pub view: wgpu::TextureView,
    translucent: wgpu::Texture,
    pub translucent_view: wgpu::TextureView,
    pub color_view: wgpu::TextureView,
    pub sampler: wgpu::Sampler,
    /// `[shadow] data`: what the pack's `shadow` writes beside the depth, cleared to 0 (`set_data`).
    pub data: Vec<wgpu::TextureView>,
    /// The shadow passes draw into `data` (`[shadow] stage` runs); else they keep their 0.
    pub data_drawn: bool,
    /// The 1×1 map still holds the zeroes it was made with.
    blank_uncleared: bool,
}

impl ShadowMap {
    pub fn new(device: &wgpu::Device, settings: Option<&Settings>) -> Self {
        let size = settings.map_or(1, |s| s.resolution);
        let texture = |label, format, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: size,
                    height: size,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::RENDER_ATTACHMENT
                    | usage,
                view_formats: &[],
            })
        };
        let depth = texture(
            "Native shader pack shadow map",
            wgpu::TextureFormat::Depth32Float,
            wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
        );
        let terrain = texture(
            "Native shader pack terrain shadow map",
            wgpu::TextureFormat::Depth32Float,
            wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
        );
        let translucent = texture(
            "Native shader pack translucent shadow map",
            wgpu::TextureFormat::Depth32Float,
            wgpu::TextureUsages::COPY_DST,
        );
        let color = texture(
            "Native shader pack shadow colour",
            SHADOW_COLOR,
            wgpu::TextureUsages::empty(),
        );
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("Native shader pack shadow comparison"),
            compare: Some(wgpu::CompareFunction::LessEqual),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self {
            view: depth.create_view(&Default::default()),
            depth,
            terrain,
            cached: None,
            translucent_view: translucent.create_view(&Default::default()),
            translucent,
            color_view: color.create_view(&Default::default()),
            sampler,
            data: Vec::new(),
            data_drawn: false,
            blank_uncleared: settings.is_none(),
        }
    }

    /// Makes the `[shadow] data` targets of `formats`, the map's size.
    pub fn set_data(&mut self, device: &wgpu::Device, formats: &[wgpu::TextureFormat]) {
        self.data = (formats.iter())
            .map(|&format| {
                device
                    .create_texture(&wgpu::TextureDescriptor {
                        label: Some("Native shader pack shadow data"),
                        size: self.depth.size(),
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format,
                        usage: wgpu::TextureUsages::TEXTURE_BINDING
                            | wgpu::TextureUsages::RENDER_ATTACHMENT,
                        view_formats: &[],
                    })
                    .create_view(&Default::default())
            })
            .collect();
    }

    /// The data targets' attachments, cleared to 0 or loaded.
    fn data_attachments(&self, clear: bool) -> Vec<Option<wgpu::RenderPassColorAttachment<'_>>> {
        (self.data.iter().filter(|_| self.data_drawn))
            .map(|view| {
                Some(wgpu::RenderPassColorAttachment {
                    view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: if clear {
                            wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
                        } else {
                            wgpu::LoadOp::Load
                        },
                        store: wgpu::StoreOp::Store,
                    },
                })
            })
            .collect()
    }

    /// A depth pass into the map that clears it to "far".
    pub fn begin<'e>(
        &self,
        encoder: &'e mut wgpu::CommandEncoder,
        label: &str,
        timing: Option<&mut super::pack_timing::PassTiming>,
    ) -> wgpu::RenderPass<'e> {
        self.depth_pass(encoder, label, wgpu::LoadOp::Clear(1.0), timing)
    }

    /// A depth pass that adds to the map. Entities draw here, after the translucent map was
    /// copied: where one casts, the solid map is the darker and decides.
    pub fn begin_entities<'e>(
        &self,
        encoder: &'e mut wgpu::CommandEncoder,
        label: &str,
    ) -> wgpu::RenderPass<'e> {
        self.depth_pass(encoder, label, wgpu::LoadOp::Load, None)
    }

    fn depth_pass<'e>(
        &self,
        encoder: &'e mut wgpu::CommandEncoder,
        label: &str,
        load: wgpu::LoadOp<f32>,
        timing: Option<&mut super::pack_timing::PassTiming>,
    ) -> wgpu::RenderPass<'e> {
        let clear = matches!(load, wgpu::LoadOp::Clear(_));
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(label),
            timestamp_writes: timing.and_then(|t| t.writes(label)),
            color_attachments: &self.data_attachments(clear),
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.view,
                depth_ops: Some(wgpu::Operations {
                    load,
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        })
    }

    /// The translucent pass: the solid terrain's map copied into the translucent one, which it
    /// goes on drawing into, and the colour cleared to white (nothing to pass through).
    pub fn begin_translucent<'e>(
        &self,
        encoder: &'e mut wgpu::CommandEncoder,
        label: &str,
        timing: Option<&mut super::pack_timing::PassTiming>,
    ) -> wgpu::RenderPass<'e> {
        encoder.copy_texture_to_texture(
            self.depth.as_image_copy(),
            self.translucent.as_image_copy(),
            self.depth.size(),
        );
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(label),
            timestamp_writes: timing.and_then(|t| t.writes(label)),
            color_attachments: &std::iter::once(Some(wgpu::RenderPassColorAttachment {
                view: &self.color_view,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                    store: wgpu::StoreOp::Store,
                },
            }))
            .chain(self.data_attachments(false))
            .collect::<Vec<_>>(),
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.translucent_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        })
    }

    /// Copies the map from `from` into `to`, both of its size.
    fn copy(encoder: &mut wgpu::CommandEncoder, from: &wgpu::Texture, to: &wgpu::Texture) {
        encoder.copy_texture_to_texture(from.as_image_copy(), to.as_image_copy(), from.size());
    }

    /// Clears the 1×1 map of a pack without `[shadow]` once.
    pub fn clear_blank(&mut self, encoder: &mut wgpu::CommandEncoder) {
        if std::mem::take(&mut self.blank_uncleared) {
            drop(self.begin(encoder, "Native shader pack shadow map clear", None));
            drop(self.begin_translucent(encoder, "Native shader pack shadow colour clear", None));
        }
    }
}

/// The pipelines that draw terrain into the shadow map, for the renderer's instanced draws and,
/// where they run, its flat ones, and the frame they read (group 3, the uniform alone: the
/// stages' own group 3 also holds the map being drawn).
pub struct NativeShadow {
    pub solid: wgpu::RenderPipeline,
    pub flat: Option<wgpu::RenderPipeline>,
    /// The translucent terrain's draws into the translucent map and the colour, instanced and
    /// flat.
    pub translucent: wgpu::RenderPipeline,
    pub flat_translucent: Option<wgpu::RenderPipeline>,
    /// The entities' draw, with the entities' group 0 (`ENTITY_ENTRIES`).
    pub entity: wgpu::RenderPipeline,
    pub group: wgpu::BindGroup,
    /// `[displacement]`'s grid (gfx/displace.rs's shadow list).
    pub displaced: Option<wgpu::RenderPipeline>,
    /// The pack's `[vertex]` stage places the terrain's corners, maybe anew each frame (waving
    /// plants): its map is never kept for the Shadow Cache.
    pub moving: bool,
}

/// The entity draw's shader. Like the terrain's (`shader_source`), it declares `Frame` without
/// the field only some packs' preludes have (`moon_phase`).
fn entity_source() -> String {
    format!(
        "{}@group({GROUP}) @binding(0) var<uniform> frame: Frame;\n{}{ENTITY_ENTRIES}",
        FrameInputs::declared_wgsl(true, true, false, false, false, false),
        horizon_shader_api::stages::SHADOW_HELPERS,
    )
}

/// The entity draw's shader under `[shadow] stage`: the material stage's module, which holds
/// `shadow` (and declares the frame), with the entries.
fn entity_stage_source(material: &str, data: usize) -> String {
    format!(
        "{material}{}{ENTITY_ENTRIES}{}",
        horizon_shader_api::stages::PBR_STUB,
        entity_stage_entries(data)
    )
}

/// The shadow pass's entity pipeline: the entities' vertices and group 0, the frame at group 3.
fn entity_pipeline(
    device: &wgpu::Device,
    entities: &wgpu::BindGroupLayout,
    frame_layout: &wgpu::BindGroupLayout,
    stage: Option<(&str, &[wgpu::TextureFormat])>,
    constants: &[(String, f64)],
) -> Result<wgpu::RenderPipeline, String> {
    let text = match stage {
        Some((material, data)) => entity_stage_source(material, data.len()),
        None => entity_source(),
    };
    let parsed = naga::front::wgsl::parse_str(&text)
        .map_err(|e| format!("entity shadow pass: {}", e.emit_to_string(&text)))?;
    let constants = super::native_post::present_constants(&parsed, constants);
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("Native shader pack entity shadow"),
        source: wgpu::ShaderSource::Naga(std::borrow::Cow::Owned(parsed)),
    });
    let targets: Vec<_> = (stage.map_or(&[][..], |s| s.1).iter())
        .map(|&format| {
            Some(wgpu::ColorTargetState {
                format,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })
        })
        .collect();
    let fragment = if stage.is_some() {
        "horizon_entity_shadow_fs_stage"
    } else {
        "horizon_entity_shadow_fs"
    };
    let mut groups: [Option<&wgpu::BindGroupLayout>; GROUP as usize + 1] = Default::default();
    groups[0] = Some(entities);
    groups[GROUP as usize] = Some(frame_layout);
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("Native shader pack entity shadow"),
        bind_group_layouts: &groups,
        ..Default::default()
    });
    let attributes =
        wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2, 2 => Uint32, 3 => Unorm8x4];
    Ok(
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Native shader pack entity shadow"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("horizon_entity_shadow_vs"),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &constants,
                    ..Default::default()
                },
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<super::Vertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &attributes,
                })],
            },
            // Both sides, as the terrain: thin parts (ears, item quads) cast from either.
            primitive: wgpu::PrimitiveState {
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::LessEqual),
                stencil: Default::default(),
                bias: wgpu::DepthBiasState {
                    constant: 0,
                    slope_scale: 1.5,
                    clamp: 0.0,
                },
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some(fragment),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &constants,
                    ..Default::default()
                },
                targets: &targets,
            }),
            multiview_mask: None,
            cache: None,
        }),
    )
}

/// `horizon_shadow_solid(layer)`: whether the sprite layer's id, out of `materials`
/// (`(layer, id)`), is one of the pack's `solid` ones.
fn shadow_solid(materials: &[(u32, u32)], solid: &[u32]) -> String {
    let layers: Vec<String> = materials
        .iter()
        .filter(|(_, id)| solid.contains(id))
        .map(|(layer, _)| format!("{layer}u"))
        .collect();
    let cases = if layers.is_empty() {
        String::new()
    } else {
        format!("        case {}: {{ return true; }}\n", layers.join(", "))
    };
    format!(
        "fn horizon_shadow_solid(layer: u32) -> bool {{\n    switch layer {{\n{cases}        \
         default: {{ return false; }}\n    }}\n}}\n"
    )
}

/// The shadow pass's shader: the frame, Horizon's terrain, and the entries, with the layers
/// `solid` of `shadow_solid`. Under `[displacement]` (`grid`: the material stage's source, which
/// holds the vertex stage and `displacement`), its grid too.
/// Under `[shadow] stage` (`stage`: the material stage's source, which holds `shadow`, and how
/// many `data` targets it writes), the module is the material's as for the grid, with the
/// stage's entries (`stage_entries`).
fn shader_source(
    solid: &str,
    vertex: Option<&str>,
    materials: &[(u32, u32)],
    grid: Option<&str>,
    stage: Option<(&str, usize)>,
) -> String {
    let table = super::native_material::layer_table("horizon_sprite_material", materials);
    let (head, displace) = match (grid, vertex) {
        (None, _) if let Some((material, _)) = stage => (
            format!(
                "{material}{}{table}{UNTAKEN}",
                horizon_shader_api::stages::PBR_STUB
            ),
            if vertex.is_some() {
                super::native_material::DISPLACE_PACK
            } else {
                super::native_material::DISPLACE_VANILLA
            },
        ),
        (Some(material), _) => (
            format!(
                "{material}{}{table}{}{}{GRID_ENTRIES}",
                horizon_shader_api::stages::PBR_STUB,
                super::displace::RELIEF,
                // The grid's lit colour is the material's (`lit_tint`); the shadow map has no
                // use for it.
                super::native_material::lit_marks(super::displace::GRID, false),
            ),
            if vertex.is_some() {
                super::native_material::DISPLACE_PACK
            } else {
                super::native_material::DISPLACE_VANILLA
            },
        ),
        (None, Some(stage)) => (
            format!("{stage}{table}{UNTAKEN}"),
            super::native_material::DISPLACE_PACK,
        ),
        (None, None) => (
            format!(
                "{}@group({GROUP}) @binding(0) var<uniform> frame: Frame;\n{}{UNTAKEN}",
                FrameInputs::declared_wgsl(true, true, false, false, false, false),
                horizon_shader_api::stages::SHADOW_HELPERS,
            ),
            super::native_material::DISPLACE_VANILLA,
        ),
    };
    let staged = stage.map_or(String::new(), |(_, data)| {
        stage_entries(data, grid.is_some())
    });
    format!(
        "{head}// Horizon's terrain (terrain.wgsl)\n{}{solid}{}{displace}{}{ENTRIES}{staged}",
        prefixed(
            &(super::wgsl_prefix::HDR_LIGHT.to_owned()
                + section(TERRAIN, "struct Globals {", "// Sky (SkyRenderer)")),
            PREFIX
        ),
        super::native_post::line_helpers(false),
        super::native_material::section_corner(),
    )
}

/// `[shadow] stage`: the material stage, which holds `shadow`, and the `data` targets it writes.
#[derive(Clone, Copy)]
pub struct ShadowStage<'a> {
    pub material: &'a horizon_shader_api::check::CheckedStage,
    pub data: &'a [horizon_shader_api::manifest::ShadowData],
}

/// The format of a `[shadow] data` target.
pub fn data_format(data: horizon_shader_api::manifest::ShadowData) -> wgpu::TextureFormat {
    match data {
        horizon_shader_api::manifest::ShadowData::Rgba8 => wgpu::TextureFormat::Rgba8Unorm,
        horizon_shader_api::manifest::ShadowData::Rgba16f => wgpu::TextureFormat::Rgba16Float,
    }
}

impl NativeShadow {
    pub fn new(
        device: &wgpu::Device,
        shape: &TerrainShape<'_>,
        frame: &super::native_post::NativeFrame,
        solid_materials: &[u32],
        vertex: Option<&horizon_shader_api::check::CheckedStage>,
        constants: &[(String, f64)],
        grid: Option<ShadowGrid<'_>>,
        stage: Option<ShadowStage<'_>>,
    ) -> Result<Self, String> {
        let text = shader_source(
            &(shadow_solid(shape.sprite_materials, solid_materials)
                + super::looks::wgsl(shape.looks.is_some())),
            vertex.map(|s| s.source.as_str()),
            shape.sprite_materials,
            grid.as_ref().map(|g| g.material.source.as_str()),
            stage.map(|s| (s.material.source.as_str(), s.data.len())),
        );
        let data: Vec<wgpu::TextureFormat> = stage.map_or(Vec::new(), |s| {
            s.data.iter().map(|&d| data_format(d)).collect()
        });
        // The vertex stage's call (`DISPLACE_PACK`) passes `shaded_tint` where its input has it.
        let shaded = vertex.is_some_and(horizon_shader_api::check::CheckedStage::shaded_tint);
        let text = horizon_shader_api::stages::shaded_entries(&text, shaded);
        let staged = vertex.is_some();
        let module = naga::front::wgsl::parse_str(&text)
            .map_err(|e| format!("shadow pass: {}", e.emit_to_string(&text)))?;
        let all_constants = constants;
        let mut constants = super::native_post::present_constants(&module, constants);
        constants.extend([
            ("horizon_terrain_SPRITE_ARRAYS", shape.sprites[0]),
            ("horizon_terrain_SPRITE_SPLIT", shape.sprites[1]),
        ]);
        if let Some(g) = &grid {
            constants.extend([
                ("horizon_displace_distance", f64::from(g.distance)),
                ("horizon_displace_cells", f64::from(g.cells)),
                ("horizon_displace_steps", f64::from(u8::from(g.steps))),
            ]);
        }
        let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let internal = device.push_error_scope(wgpu::ErrorFilter::Internal);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Native shader pack shadow"),
            source: wgpu::ShaderSource::Naga(std::borrow::Cow::Owned(module)),
        });
        // The frame alone, and under `[displacement]` the height maps its grid moves by.
        // `shadow` reads the frame in the fragment stage.
        let frame_entry = wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: if stage.is_some() {
                wgpu::ShaderStages::VERTEX_FRAGMENT
            } else {
                wgpu::ShaderStages::VERTEX
            },
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: wgpu::BufferSize::new(size_of::<FrameInputs>() as u64),
            },
            count: None,
        };
        let normals_entry = wgpu::BindGroupLayoutEntry {
            binding: 12,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2Array,
                multisampled: false,
            },
            count: None,
        };
        let layout_entries: Vec<_> = std::iter::once(frame_entry)
            .chain(grid.is_some().then_some(normals_entry))
            .collect();
        let frame_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Native shader pack shadow frame"),
            entries: &layout_entries,
        });
        let group_entries: Vec<_> = std::iter::once(wgpu::BindGroupEntry {
            binding: 0,
            resource: frame.buffer.as_entire_binding(),
        })
        .chain(grid.as_ref().map(|g| wgpu::BindGroupEntry {
            binding: 12,
            resource: wgpu::BindingResource::TextureView(g.normals),
        }))
        .collect();
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Native shader pack shadow frame"),
            layout: &frame_layout,
            entries: &group_entries,
        });
        let layout = |flat: Option<&wgpu::BindGroupLayout>| {
            let mut groups: [Option<&wgpu::BindGroupLayout>; GROUP as usize + 1] =
                Default::default();
            groups[0] = Some(shape.globals);
            groups[1] = flat;
            groups[super::looks::GROUP as usize] = shape.looks;
            groups[GROUP as usize] = Some(&frame_layout);
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("Native shader pack shadow"),
                bind_group_layouts: &groups,
                ..Default::default()
            })
        };
        let instance_attributes = wgpu::vertex_attr_array![5=>Float32x4];
        let vertices = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<super::TerrainVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &super::TERRAIN_ATTRIBUTES,
        };
        let instances = wgpu::VertexBufferLayout {
            array_stride: 16,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &instance_attributes,
        };
        let target = |format| {
            Some(wgpu::ColorTargetState {
                format,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })
        };
        // The stage's `data` targets after the translucent pass's colour.
        let data_targets: Vec<_> = data.iter().map(|&f| target(f)).collect();
        let color_targets: Vec<_> = std::iter::once(target(SHADOW_COLOR))
            .chain(data_targets.iter().cloned())
            .collect();
        let suffix = if stage.is_some() { "_stage" } else { "" };
        let pipeline_with = |layout: &wgpu::PipelineLayout,
                             vertex: &str,
                             buffers: &[Option<wgpu::VertexBufferLayout<'_>>],
                             fragment: &str| {
            let translucent = fragment == "horizon_shadow_fs_translucent";
            let fragment = format!("{fragment}{suffix}");
            // The vertex stage's (`DISPLACE_PACK`): a fluid of this pass is water.
            let mut constants = constants.clone();
            if staged {
                constants.push((
                    "horizon_material_translucent",
                    f64::from(u8::from(translucent)),
                ));
            }
            let options = wgpu::PipelineCompilationOptions {
                constants: &constants,
                ..Default::default()
            };
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("Native shader pack shadow"),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some(vertex),
                    compilation_options: options.clone(),
                    buffers,
                },
                // Both sides: the quads that face the light are drawn (`facing_runs`), and
                // plants' crossed quads cast from either side.
                primitive: wgpu::PrimitiveState {
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::LessEqual),
                    stencil: Default::default(),
                    bias: wgpu::DepthBiasState {
                        constant: 0,
                        slope_scale: 1.5,
                        clamp: 0.0,
                    },
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(&fragment),
                    compilation_options: options,
                    targets: if translucent {
                        &color_targets
                    } else {
                        &data_targets
                    },
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let pipeline = |layout: &wgpu::PipelineLayout,
                        vertex: &str,
                        buffers: &[Option<wgpu::VertexBufferLayout<'_>>],
                        translucent: bool| {
            let fragment = if translucent {
                "horizon_shadow_fs_translucent"
            } else {
                "horizon_shadow_fs"
            };
            pipeline_with(layout, vertex, buffers, fragment)
        };
        let instanced = layout(None);
        let flat_layout = shape.flat.map(|group| layout(Some(group)));
        // With flat draws' page groups the solid draws read the page themselves
        // (`SECTION_CORNER`), in either layout of the solid quads, as the renderer's do.
        let solid = match &flat_layout {
            Some(paged) => pipeline(
                paged,
                "horizon_shadow_vs_section",
                &[None, Some(instances.clone())],
                false,
            ),
            None => pipeline(
                &instanced,
                "horizon_shadow_vs",
                &[Some(vertices.clone()), Some(instances.clone())],
                false,
            ),
        };
        let translucent = pipeline(
            &instanced,
            "horizon_shadow_vs",
            &[Some(vertices.clone()), Some(instances)],
            true,
        );
        let flat = flat_layout
            .as_ref()
            .map(|layout| pipeline(layout, "horizon_shadow_vs_section_flat", &[], false));
        let flat_translucent = flat_layout.as_ref().map(|layout| {
            pipeline(
                layout,
                "horizon_shadow_vs_flat",
                &[Some(vertices.clone())],
                true,
            )
        });
        let entity = entity_pipeline(
            device,
            shape.entities,
            &frame_layout,
            stage.map(|s| (s.material.source.as_str(), &data[..])),
            all_constants,
        )?;
        // The grid's corners come from its group 1, not from vertex buffers.
        let displaced = grid.as_ref().map(|g| {
            pipeline_with(
                &layout(Some(g.layout)),
                "horizon_shadow_vs_displaced",
                &[],
                "horizon_shadow_fs_displaced",
            )
        });
        let internal = pollster::block_on(internal.pop());
        if let Some(e) = internal.or(pollster::block_on(validation.pop())) {
            return Err(format!("shadow pass: {e}"));
        }
        Ok(Self {
            solid,
            flat,
            translucent,
            flat_translucent,
            entity,
            group,
            displaced,
            // A stage's data may change with the frame (the time, the camera): never kept.
            moving: vertex.is_some() || stage.is_some(),
        })
    }
}

/// What a kept terrain map was drawn for (`ShadowMap::cached`).
#[derive(Clone, Copy, PartialEq)]
struct ShadowKey {
    /// `frame.shadow_view_proj`, to the bit.
    view: [[u32; 4]; 4],
    /// The frame's `shadow_scene_revision`.
    scene: (u64, u64),
    flat: bool,
    draws: [u32; 3],
}

impl super::native_pack::NativePack {
    /// The shadow camera's view this frame, for a pack with `[shadow]`.
    pub fn shadow_request(&self, frame: &super::Frame) -> Option<super::external::ShadowView> {
        self.shadow.as_ref()?;
        self.frame.shadow_view(frame)
    }

    /// The pack's shadow passes (`[shadow]`): the solid terrain the light sees into its shadow
    /// map, the translucent over a copy of it, then the entities. A pack without one gets its
    /// 1×1 map cleared to "far" once.
    pub fn draw_shadow(&mut self, draws: ShadowDraws<'_>) {
        let ShadowDraws {
            encoder,
            timing,
            lists,
        } = draws;
        self.frame.shadow_map.clear_blank(encoder);
        let (Some(lists), Some(shadow)) = (lists, &self.shadow) else {
            return;
        };
        // The Shadow Cache: while the light's view (the matrix the pack reads), the scene and
        // what the light's lists draw stay as they were, the terrain's maps are last frame's
        // and only the entities draw again. `[displacement]` and `[vertex]` are the pack's own
        // code, which may move the terrain each frame: never kept.
        let key = (lists.cache)
            .filter(|_| self.displacement.is_none() && !shadow.moving)
            .map(|scene| ShadowKey {
                view: self.frame.shadow_view_proj.map(|c| c.map(f32::to_bits)),
                scene,
                flat: lists.flat_frame,
                draws: lists.draws,
            });
        let map = &self.frame.shadow_map;
        let hit = key.is_some() && map.cached == key;
        if hit {
            ShadowMap::copy(encoder, &map.terrain, &map.depth);
        } else {
            self.draw_terrain_shadow(encoder, &lists, shadow, timing, key.is_some());
        }
        let map = &mut self.frame.shadow_map;
        map.cached = key;
        let (quads, shadow_only) = (lists.entity_quads, lists.shadow_only_quads);
        if quads > 0 || shadow_only > 0 {
            let mut pass = map.begin_entities(encoder, "Native shader pack entity shadow");
            pass.set_pipeline(&shadow.entity);
            pass.set_bind_group(0, lists.entity_group, &[]);
            pass.set_bind_group(GROUP, &shadow.group, &[]);
            pass.set_vertex_buffer(0, lists.entity_vertices.slice(..));
            pass.set_index_buffer(lists.sections.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..quads * 6, 0, 0..1);
            // Before the GPU-posed outlines (`EntityBatch::append_shadow_only`).
            let first = lists.outline_base - shadow_only * 4;
            pass.draw_indexed(0..shadow_only * 6, first as i32, 0..1);
        }
    }

    /// The solid terrain into the map (kept in `terrain` too when `keep`), then the translucent
    /// over a copy of it.
    fn draw_terrain_shadow(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        lists: &super::external::ShadowLists<'_>,
        shadow: &NativeShadow,
        mut timing: Option<&mut super::pack_timing::PassTiming>,
        keep: bool,
    ) {
        let map = &self.frame.shadow_map;
        let sections = &lists.sections;
        let [first, solid, translucent] = lists.draws;
        let mut pass = map.begin(encoder, "Native shader pack shadow", timing.as_deref_mut());
        pass.set_bind_group(0, lists.group, &[]);
        pass.set_bind_group(GROUP, &shadow.group, &[]);
        if lists.flat_frame
            && let Some(flat) = sections.flat
            && let Some(pipeline) = &shadow.flat
        {
            pass.set_pipeline(pipeline);
            let [first, translucent] = flat.shadow_calls;
            flat.draw(
                &mut pass,
                &flat.calls[first..translucent],
                sections.flat_vertices(),
            );
        } else if !lists.flat_frame {
            pass.set_pipeline(&shadow.solid);
            pass.set_index_buffer(sections.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.set_vertex_buffer(1, lists.instances.slice(..));
            let pulled = sections.flat.is_some();
            sections.draw(&mut pass, lists.indirect, 0, first, solid, pulled);
        }
        // `[displacement]`'s grid casts in place of the flat quads it took over.
        if let Some((d, picks, pipeline)) = self
            .displacement
            .as_ref()
            .and_then(|d| Some((d, d.shadow.as_ref()?, shadow.displaced.as_ref()?)))
        {
            d.draw(&mut pass, picks, pipeline);
        }
        drop(pass);
        if keep {
            ShadowMap::copy(encoder, &map.depth, &map.terrain);
        }
        let mut pass =
            map.begin_translucent(encoder, "Native shader pack translucent shadow", timing);
        pass.set_bind_group(0, lists.group, &[]);
        pass.set_bind_group(GROUP, &shadow.group, &[]);
        if lists.flat_frame
            && let Some(flat) = sections.flat
            && let Some(pipeline) = &shadow.flat_translucent
        {
            pass.set_pipeline(pipeline);
            let [_, translucent] = flat.shadow_calls;
            flat.draw(
                &mut pass,
                &flat.calls[translucent..],
                sections.flat_vertices(),
            );
        } else if !lists.flat_frame {
            pass.set_pipeline(&shadow.translucent);
            pass.set_index_buffer(sections.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.set_vertex_buffer(1, lists.instances.slice(..));
            sections.draw(
                &mut pass,
                lists.indirect,
                0,
                first + solid,
                translucent,
                false,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shadow_shader_validates() {
        for materials in [&[][..], &[(3, 7), (4, 8), (9, 7)][..]] {
            let text = shader_source(
                &(shadow_solid(materials, &[7]) + crate::gfx::looks::NO_LOOK_WGSL),
                None,
                materials,
                None,
                None,
            );
            let module = naga::front::wgsl::parse_str(&text).unwrap();
            naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::all(),
            )
            .validate(&module)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&text)));
        }
    }

    /// The shadow shaders declare the whole frame, whatever the pack's keys: the SHA-256 of
    /// `Frame`'s WGSL, so every pack's shadow pass is the same WGSL.
    #[test]
    fn the_shadow_shaders_declare_the_frame_as_before() {
        use sha2::{Digest, Sha256};
        let frame = FrameInputs::declared_wgsl(true, true, false, false, false, false);
        assert_eq!(
            format!("{:x}", Sha256::digest(&frame)),
            "88afec7c6709091383bffd26f431131ac68e2f6fd5d1079dd7febb591209211a"
        );
        assert!(entity_source().starts_with(&frame));
        let solid = shader_source(&shadow_solid(&[], &[7]), None, &[], None, None);
        assert!(solid.starts_with(&frame));
    }

    #[test]
    fn the_shadow_shader_with_the_displaced_grid_validates() {
        use horizon_shader_api::{MANIFEST, Pack, StageKind, check};
        let manifest = "schema = 1\nid = \"t\"\nname = \"T\"\nversion = \"1\"\napi = \"0.2\"\n\
            [material]\nfile = \"material.wgsl\"\n[shadow]\n[displacement]\n";
        let material = "fn material(input: MaterialInput) -> Surface {\n    \
                return Surface(input.albedo);\n}\n\
            fn displacement(input: DisplacementInput) -> f32 {\n    \
                return (1.0 - input.height) * 0.125;\n}\n";
        let files = [(MANIFEST, manifest), ("material.wgsl", material)]
            .map(|(n, t)| (n.to_owned(), t.as_bytes().to_vec()))
            .into();
        let report = check(&Pack::from_files(files).unwrap()).unwrap();
        let stage = report
            .stages
            .iter()
            .find(|s| s.kind == StageKind::Material)
            .unwrap();
        let materials = [(3, 7)];
        let text = shader_source(
            &(shadow_solid(&materials, &[7]) + crate::gfx::looks::NO_LOOK_WGSL),
            None,
            &materials,
            Some(&stage.source),
            None,
        );
        let module = naga::front::wgsl::parse_str(&text)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&text)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&text)));
        for entry in ["horizon_shadow_vs_displaced", "horizon_shadow_fs_displaced"] {
            assert!(
                module.entry_points.iter().any(|e| e.name == entry),
                "{entry}"
            );
        }
    }

    #[test]
    fn the_shadow_stage_validates_with_its_data_with_and_without_the_grid() {
        use horizon_shader_api::{MANIFEST, Pack, StageKind, check};
        let validate = |text: &str| {
            let module = naga::front::wgsl::parse_str(text)
                .unwrap_or_else(|e| panic!("{}", e.emit_to_string(text)));
            naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::all(),
            )
            .validate(&module)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(text)));
            module
        };
        for (data, grid) in [(0, false), (1, false), (2, true)] {
            let data_line = [
                "",
                "data = [\"rgba8\"]\n",
                "data = [\"rgba8\", \"rgba16f\"]\n",
            ][data];
            let manifest = format!(
                "schema = 1\nid = \"t\"\nname = \"T\"\nversion = \"1\"\napi = \"0.2\"\n\
                [material]\nfile = \"material.wgsl\"\n[shadow]\nstage = true\n{data_line}{}",
                if grid { "[displacement]\n" } else { "" },
            );
            let mut material = "fn material(input: MaterialInput) -> Surface {\n    \
                    return Surface(input.albedo);\n}\n\
                fn shadow(input: ShadowInput) -> vec4<f32> {\n    \
                    set_shadow_data1(vec4(input.normal, 1.0));\n    \
                    return vec4(input.color.rgb * frame.light_direction.y, 1.0);\n}\n"
                .to_owned();
            if grid {
                material += "fn displacement(input: DisplacementInput) -> f32 {\n    \
                    return 0.0;\n}\n";
            }
            let files = [(MANIFEST, manifest.as_str()), ("material.wgsl", &material)]
                .map(|(n, t)| (n.to_owned(), t.as_bytes().to_vec()))
                .into();
            let report = check(&Pack::from_files(files).unwrap())
                .unwrap_or_else(|e| panic!("{manifest}: {e:?}"));
            let stage = report
                .stages
                .iter()
                .find(|s| s.kind == StageKind::Material)
                .unwrap();
            let materials = [(3, 7)];
            let module = validate(&shader_source(
                &(shadow_solid(&materials, &[7]) + crate::gfx::looks::NO_LOOK_WGSL),
                None,
                &materials,
                grid.then_some(stage.source.as_str()),
                Some((&stage.source, data)),
            ));
            let mut entries = vec![
                "horizon_shadow_fs_stage",
                "horizon_shadow_fs_translucent_stage",
            ];
            if grid {
                entries.push("horizon_shadow_fs_displaced_stage");
            }
            for entry in entries {
                assert!(
                    module.entry_points.iter().any(|e| e.name == entry),
                    "{entry}"
                );
            }
            let entity = validate(&entity_stage_source(&stage.source, data));
            assert!(
                (entity.entry_points.iter()).any(|e| e.name == "horizon_entity_shadow_fs_stage")
            );
        }
    }

    #[test]
    fn only_the_layers_of_solid_ids_lose_their_cutouts() {
        let materials = [(3, 7), (4, 8), (9, 7)];
        assert!(shadow_solid(&materials, &[7]).contains("case 3u, 9u: { return true; }"));
        assert!(!shadow_solid(&materials, &[]).contains("case"));
        assert!(!shadow_solid(&materials, &[5]).contains("case"));
    }

    #[test]
    fn the_entity_shader_validates() {
        let text = entity_source();
        let module = naga::front::wgsl::parse_str(&text).unwrap();
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&text)));
    }

    #[test]
    fn what_the_camera_stands_on_is_inside_the_shadow_cameras_depth() {
        let shadow = camera(&Settings::default());
        let (view, projection) = super::super::pack_uniforms::shadow_camera(
            glam::Vec3::new(0.3, 0.9, 0.0).normalize(),
            glam::DVec3::new(-2064.5, 246.0, -4304.5),
            &shadow,
        );
        // Up to the build height's span below a player flying high, as well as above them.
        for y in [64.0, 0.0, -64.0, -200.0, -384.0] {
            let clip = projection * view * glam::Vec4::new(0.0, y, 0.0, 1.0);
            assert!(clip.is_finite(), "{clip}");
            assert!((-1.0..=1.0).contains(&clip.z), "{clip}");
        }
    }

    #[test]
    fn the_centre_stays_near_the_player_on_both_sides_of_zero() {
        let shadow = camera(&Settings::default());
        let light = glam::Vec3::Y;
        for x in [5.5, -5.5, -2064.5, 2064.5] {
            let camera = glam::DVec3::new(x, 64.0, x);
            let (view, _) = super::super::pack_uniforms::shadow_camera(light, camera, &shadow);
            let centre = view.inverse().w_axis.truncate();
            assert!(centre.x.abs() <= SNAP / 2.0, "{x}: {centre}");
            assert!(centre.z.abs() <= SNAP / 2.0, "{x}: {centre}");
        }
    }

    #[test]
    fn the_distortion_brings_the_centre_texel_to_a_32nd_of_a_block() {
        // 2048 texels over 256 blocks: an 8th of a block each, magnified 4 times.
        assert!((distortion(128.0, 2048) - 0.75).abs() < 1e-6);
        // Already that fine: no distortion.
        assert_eq!(distortion(32.0, 2048), 0.0);
        assert_eq!(distortion(10_000.0, 1024), 0.95);
    }
}
