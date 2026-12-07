//! Horizon Extras' dynamic lights (docs/extras.md): a torch, lantern or other light source held by
//! a player or mob, dropped as an item, or an entity on fire lights the blocks and entities
//! around it. Not in vanilla; off by default.
//!
//! Client-only and at render time: the light engine, chunk meshes and saves never see it. Each
//! frame the game picks the [`MAX`] sources nearest the camera; terrain.wgsl and entity.wgsl
//! raise a vertex's block light to `level - distance` (one level per block, as block light falls
//! off) when that is brighter. Off, the list is empty and the shaders skip the loop.
use crate::blocks::BlockFacts;
use glam::DVec3;
use horizon_world::registry::BlockRegistry;
use std::collections::HashMap;

/// Lights the shaders read: `Globals.dynamic_lights` in gfx.rs, terrain.wgsl and entity.wgsl.
pub const MAX: usize = 16;
/// Camera-relative position and radius; RGB intensity in a second vec4. The shaders read it as a flat
/// `array<vec4<f32>, 32>` (nested arrays need ARB_arrays_of_arrays, absent from GL below 4.3).
pub type Colored = [[f32; 4]; 2];

/// Nearest validated native visual lights; never enters gameplay lighting.
pub fn select_colored(
    sources: impl Iterator<Item = ([f64; 3], u32, f32, f32)>,
    camera: DVec3,
) -> Vec<Colored> {
    let mut nearest: Vec<_> = sources.collect();
    nearest.sort_by(|a, b| {
        (DVec3::from(a.0) - camera)
            .length_squared()
            .total_cmp(&(DVec3::from(b.0) - camera).length_squared())
    });
    nearest
        .into_iter()
        .take(MAX)
        .map(|(at, rgb, radius, intensity)| {
            let at = (DVec3::from(at) - camera).as_vec3();
            [
                [at.x, at.y, at.z, radius],
                [
                    ((rgb >> 16) & 255) as f32 / 255.0,
                    ((rgb >> 8) & 255) as f32 / 255.0,
                    (rgb & 255) as f32 / 255.0,
                    intensity,
                ],
            ]
        })
        .collect()
}
/// What an entity on fire gives off, as a lit campfire or fire block does.
pub const BURNING: u8 = 15;
/// Sources farther than this from the camera light nothing it can see well.
const REACH: f64 = 96.0;

/// How brightly each item glows when held or dropped.
#[derive(Debug, Default)]
pub struct Luminance(HashMap<String, u8>);

impl Luminance {
    /// A block item glows like its block's default state (`getLightEmission`): torches 14,
    /// lanterns and glowstone 15, a lit redstone torch 7; a furnace's item, unlit, not at all.
    pub fn new(facts: &BlockFacts, registry: &BlockRegistry) -> Self {
        let mut map = HashMap::new();
        for (id, state) in facts.states.iter().enumerate() {
            if state.emission == 0 || *state.item != *state.name {
                continue;
            }
            if registry.default_state(&state.name).map(|d| d.0 as usize) == Some(id) {
                map.insert(state.item.to_string(), state.emission);
            }
        }
        // A bucket of lava glows as lava does.
        map.insert("minecraft:lava_bucket".into(), 15);
        Self(map)
    }

    pub fn of(&self, item: &str) -> u8 {
        self.0.get(item).copied().unwrap_or(0)
    }

    /// The HDR tier of an item that glows, as its block's (`mesher::hdr_tier`), 0 for the rest.
    pub fn hdr_tier(&self, item: &str) -> u8 {
        let name = item.strip_prefix("minecraft:").unwrap_or(item);
        crate::mesher::hdr_tier(name, self.of(item)) & !crate::mesher::WHOLE
    }

    #[cfg(test)]
    fn from_pairs(pairs: &[(&str, u8)]) -> Self {
        Self(pairs.iter().map(|(k, v)| (k.to_string(), *v)).collect())
    }
}

/// One light this frame: where it is (world space) and its level, 1 to 15.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Source {
    pub at: DVec3,
    pub level: u8,
}

/// The [`MAX`] sources nearest `camera` within reach, as the shaders read them: camera-relative
/// position and level. Overwrites `out`.
pub fn select(sources: &[Source], camera: DVec3, out: &mut Vec<[f32; 4]>) {
    select_iter(sources.iter().copied(), camera, out);
}

/// Streaming selection with the same stable distance order as [`select`]. Only the best
/// [`MAX`] sources are kept, and each source's distance is evaluated once.
pub fn select_iter(
    sources: impl IntoIterator<Item = Source>,
    camera: DVec3,
    out: &mut Vec<[f32; 4]>,
) {
    out.clear();
    let mut near = [(
        0.0_f64,
        Source {
            at: DVec3::ZERO,
            level: 0,
        },
    ); MAX];
    let mut len = 0;
    for source in sources {
        let distance = source.at.distance_squared(camera);
        // The original <= test also rejects NaN and infinite distances.
        if source.level == 0 || !(0.0..=REACH * REACH).contains(&distance) {
            continue;
        }
        let at = near[..len].partition_point(|(d, _)| d.total_cmp(&distance).is_le());
        if at == MAX {
            continue;
        }
        // Insert after equal distances: the first MAX sources in input order win ties.
        let end = len.min(MAX - 1);
        near.copy_within(at..end, at + 1);
        near[at] = (distance, source);
        len = (len + 1).min(MAX);
    }
    out.extend(near[..len].iter().map(|(_, s)| {
        let p = (s.at - camera).as_vec3();
        [p.x, p.y, p.z, f32::from(s.level.min(15))]
    }));
}

/// The block light a vertex at `pos` (camera-relative) gets from `lights`, 0 to 15: the WGSL
/// `dynamic_block_light` in Rust, for tests.
pub fn level_at(pos: [f32; 3], lights: &[[f32; 4]]) -> f32 {
    lights.iter().fold(0.0f32, |level, l| {
        let d =
            ((pos[0] - l[0]).powi(2) + (pos[1] - l[1]).powi(2) + (pos[2] - l[2]).powi(2)).sqrt();
        level.max(l[3] - d)
    })
}

/// Cells along each side of the dynamic lights' grid for a Horizon pack (`[frame] dynamic_lights`,
/// the prelude's `dynamic_light`): one block each, centred on the camera's block.
pub const GRID: i32 = 64;

/// A dynamic light for `fill_grid`: the block it is in, its level and its `[[lights]]` colour as
/// the pack wrote it (zeros for none).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GridSource {
    pub at: [i32; 3],
    pub level: u8,
    pub color: [f32; 3],
}

/// The dynamic lights' grid with its lowest corner at `origin`, RGBA8, x fastest, then y, then
/// z: each light spreads as block light does, its level falling by `dampening` of each block it
/// enters (at least 1), so walls stop it; a cell keeps the light brightest there by the inverse
/// square of the blocks it came (its level at the source over 1 + half their square): in rgb
/// its colour scaled to a brightest channel of 1, times its level at the source over 15 (zeros for
/// a light without one), in a its level here over 15, so how far it came is the two levels apart.
/// A light outside the grid lights none of it. `dampening` is the light a block takes, 0 (air) to
/// 15 (a solid block).
pub fn fill_grid(
    sources: &[GridSource],
    origin: [i32; 3],
    dampening: impl Fn([i32; 3]) -> u8,
    out: &mut Vec<u8>,
) {
    let n = GRID as usize;
    out.clear();
    out.resize(n * n * n * 4, 0);
    let index = |p: [i32; 3]| {
        let l = [p[0] - origin[0], p[1] - origin[1], p[2] - origin[2]];
        l.iter()
            .all(|v| (0..GRID).contains(v))
            .then(|| (l[0] + l[1] * GRID + l[2] * GRID * GRID) as usize)
    };
    const SIDES: [[i32; 3]; 6] = [
        [1, 0, 0],
        [-1, 0, 0],
        [0, 1, 0],
        [0, -1, 0],
        [0, 0, 1],
        [0, 0, -1],
    ];
    // Each light spreads on its own (`levels`, the cells it reached in `reached`), then each cell
    // it reached keeps it where it outshines the light there: by its level at the source over
    // 1 + half the square of the blocks it came, so a near weak light beats a far strong one
    // and two lights meet where they are equally bright, without a seam.
    let bright = |source: u8, here: u8| {
        let came = f32::from(source - here);
        f32::from(source) / (1.0 + came * came * 0.5)
    };
    let mut levels = vec![0u8; n * n * n];
    let mut owner = vec![0u8; n * n * n]; // the source level of the light each cell keeps
    let mut reached = Vec::new();
    let mut lit = Vec::new(); // every cell a light reaches
    let mut queue = std::collections::VecDeque::new();
    for s in sources {
        let Some(start) = index(s.at) else { continue };
        let source = s.level.min(15);
        if source == 0 {
            continue;
        }
        levels[start] = source;
        reached.push(start);
        queue.push_back((s.at, source));
        while let Some((p, level)) = queue.pop_front() {
            for d in SIDES {
                let q = [p[0] + d[0], p[1] + d[1], p[2] + d[2]];
                let Some(i) = index(q) else { continue };
                let next = level.saturating_sub(dampening(q).max(1));
                if next > levels[i] {
                    if levels[i] == 0 {
                        reached.push(i);
                    }
                    levels[i] = next;
                    queue.push_back((q, next));
                }
            }
        }
        let top = s.color.into_iter().fold(0.0f32, f32::max);
        let scale = if top > 0.0 {
            f32::from(source) / 15.0 / top
        } else {
            0.0
        };
        let rgb = s
            .color
            .map(|c| (c * scale * 255.0).round().clamp(0.0, 255.0) as u8);
        for &i in &reached {
            let here = std::mem::take(&mut levels[i]);
            let kept = out[i * 4 + 3] / 17;
            if kept == 0 || bright(source, here) > bright(owner[i], kept) {
                if kept == 0 {
                    lit.push(i);
                }
                out[i * 4..i * 4 + 4].copy_from_slice(&[rgb[0], rgb[1], rgb[2], here * 17]);
                owner[i] = source;
            }
        }
        reached.clear();
    }
    // The cells round a lit one that no light reaches (walls, past the light's end) take its
    // colour at level 0: filtered against them the light dims to nothing, where against zeros
    // its colour would shrink with it and read as a light that came fewer blocks.
    let side = GRID as usize;
    for &i in &lit {
        let at = [i % side, i / side % side, i / (side * side)].map(|v| v as i32);
        for d in 0..27 {
            let q = [at[0] + d % 3 - 1, at[1] + d / 3 % 3 - 1, at[2] + d / 9 - 1];
            if !q.iter().all(|v| (0..GRID).contains(v)) {
                continue;
            }
            let j = (q[0] + q[1] * GRID + q[2] * GRID * GRID) as usize;
            if out[j * 4..j * 4 + 4] == [0; 4] {
                let rgb = [out[i * 4], out[i * 4 + 1], out[i * 4 + 2]];
                out[j * 4..j * 4 + 3].copy_from_slice(&rgb);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A light spreads a level less a block through air, a wall stops it, the light that
    /// reaches a cell strongest gives it its colour, and a light outside the grid lights none.
    #[test]
    fn the_grid_spreads_each_light_as_block_light_and_walls_stop_it() {
        let origin = [-32, -32, -32];
        let at = |out: &[u8], p: [i32; 3]| {
            let i = ((p[0] + 32) + (p[1] + 32) * GRID + (p[2] + 32) * GRID * GRID) as usize * 4;
            [out[i], out[i + 1], out[i + 2], out[i + 3] / 17]
        };
        // A wall of solid blocks at x = 3.
        let wall = |p: [i32; 3]| if p[0] == 3 { 15 } else { 0 };
        let torch = GridSource {
            at: [0, 0, 0],
            level: 14,
            color: [2.0, 1.0, 0.0],
        };
        let mut out = Vec::new();
        fill_grid(&[torch], origin, wall, &mut out);
        // Orange, scaled to 14 / 15.
        assert_eq!(at(&out, [0, 0, 0]), [238, 119, 0, 14]);
        assert_eq!(at(&out, [2, 0, 0])[3], 12);
        assert_eq!(at(&out, [0, 5, 0])[3], 9);
        assert_eq!(
            at(&out, [3, 0, 0]),
            [238, 119, 0, 0],
            "the wall, in the light's colour"
        );
        // The wall spans the grid: nothing goes round it.
        assert_eq!(at(&out, [4, 0, 0])[3], 0);
        assert_eq!(at(&out, [-14, 0, 0])[3], 0);
        let soul = GridSource {
            at: [-6, 0, 0],
            level: 10,
            color: [0.0, 0.0, 4.0],
        };
        fill_grid(&[torch, soul], origin, wall, &mut out);
        assert_eq!(
            at(&out, [-7, 0, 0]),
            [0, 0, 170, 9],
            "the soul light is stronger there"
        );
        assert_eq!(at(&out, [-2, 0, 0]), [238, 119, 0, 12]);
        // A weak light 3 blocks off outshines the torch next to it, though the torch's level
        // there is higher (10 against 6): 7 / 1.5 against 14 / 9.
        let weak = GridSource {
            at: [-3, 0, 0],
            level: 7,
            color: [1.0, 0.0, 0.0],
        };
        fill_grid(&[torch, weak], origin, wall, &mut out);
        assert_eq!(at(&out, [-4, 0, 0]), [119, 0, 0, 6]);
        assert_eq!(at(&out, [1, 0, 0]), [238, 119, 0, 13]);
        let far = GridSource {
            at: [40, 0, 0],
            level: 15,
            color: [1.0; 3],
        };
        fill_grid(&[far], origin, |_| 0, &mut out);
        assert!(out.iter().all(|&b| b == 0));
    }

    #[test]
    fn items_shine_as_their_blocks() {
        use crate::mesher::{BRIGHT, INCANDESCENT};
        let lum = Luminance::from_pairs(&[
            ("minecraft:torch", 14),
            ("minecraft:glowstone", 15),
            ("minecraft:lava_bucket", 15),
            ("minecraft:campfire", 15),
        ]);
        assert_eq!(lum.hdr_tier("minecraft:torch"), INCANDESCENT);
        assert_eq!(lum.hdr_tier("minecraft:glowstone"), BRIGHT);
        assert_eq!(lum.hdr_tier("minecraft:lava_bucket"), INCANDESCENT);
        // Items carry no sprite thresholds: only the tier, not "all over".
        assert_eq!(lum.hdr_tier("minecraft:campfire"), BRIGHT);
        assert_eq!(lum.hdr_tier("minecraft:apple"), 0);
    }

    #[test]
    fn colored_sources_are_camera_relative_and_bounded() {
        let lights = select_colored(
            (0..20).map(|x| ([x as f64, 64.0, 0.0], 0xff8040, 5.0, 0.5)),
            DVec3::new(2.0, 64.0, 0.0),
        );
        assert_eq!(lights.len(), MAX);
        assert_eq!(lights[0][0][0], 0.0);
        assert_eq!(lights[0][1], [1.0, 128.0 / 255.0, 64.0 / 255.0, 0.5]);
    }

    #[test]
    fn nearest_sources_win() {
        let camera = DVec3::new(100.0, 64.0, 100.0);
        let mut sources: Vec<Source> = (0..40)
            .map(|i| Source {
                at: camera + DVec3::new(f64::from(i), 0.0, 0.0),
                level: 14,
            })
            .collect();
        sources.push(Source {
            at: camera + DVec3::new(0.5, 0.0, 0.0),
            level: 0,
        });
        sources.push(Source {
            at: camera + DVec3::new(0.0, 0.0, 200.0),
            level: 15,
        });
        let mut out = Vec::new();
        select(&sources, camera, &mut out);
        assert_eq!(out.len(), MAX);
        assert_eq!(out[0], [0.0, 0.0, 0.0, 14.0]);
        assert_eq!(out[MAX - 1][0], (MAX - 1) as f32);
        select(&[], camera, &mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn streaming_selection_matches_stable_full_sort() {
        let camera = DVec3::new(30_000_000.0, -64.0, -30_000_000.0);
        let mut seed = 0x8469_d28b_314a_723fu64;
        let mut sources = Vec::new();
        for i in 0..2048 {
            let offset = std::array::from_fn::<_, 3, _>(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                (seed % 241) as f64 - 120.0
            });
            sources.push(Source {
                at: camera + DVec3::from(offset),
                level: (i % 22) as u8,
            });
        }
        sources.extend([
            Source {
                at: camera + DVec3::X * 96.0,
                level: 14,
            },
            Source {
                at: camera - DVec3::X * 96.0,
                level: 15,
            },
            Source {
                at: camera + DVec3::X * 96.0001,
                level: 15,
            },
            Source {
                at: DVec3::splat(f64::NAN),
                level: 15,
            },
            Source {
                at: DVec3::splat(f64::INFINITY),
                level: 15,
            },
        ]);
        let reference = |input: &[Source], camera: DVec3| {
            let mut selected: Vec<_> = input
                .iter()
                .filter(|s| s.level > 0 && s.at.distance_squared(camera) <= 96.0 * 96.0)
                .collect();
            selected.sort_by(|a, b| {
                a.at.distance_squared(camera)
                    .total_cmp(&b.at.distance_squared(camera))
            });
            selected
                .into_iter()
                .take(16)
                .map(|s| {
                    let p = (s.at - camera).as_vec3();
                    [p.x, p.y, p.z, f32::from(s.level.min(15))]
                })
                .collect::<Vec<_>>()
        };
        let mut out = vec![[999.0; 4]; 20];
        for input in [sources.clone(), sources.into_iter().rev().collect()] {
            for n in [0, 1, 15, 16, 17, 40, input.len()] {
                select_iter(input[..n].iter().copied(), camera, &mut out);
                assert_eq!(out, reference(&input[..n], camera));
            }
            select_iter(input.iter().copied(), DVec3::splat(f64::NAN), &mut out);
            assert!(out.is_empty());
        }
    }

    #[test]
    fn equal_distances_keep_first_sources_and_reach_is_inclusive() {
        // Every source ties: neither a different position nor a different light level
        // may win the sixteenth slot just because it was inserted later.
        let sources: Vec<_> = (0..40)
            .map(|i| Source {
                at: if i % 2 == 0 {
                    DVec3::X * 96.0
                } else {
                    -DVec3::X * 96.0
                },
                level: (i % 15 + 1) as u8,
            })
            .collect();
        let mut out = Vec::new();
        select_iter(sources, DVec3::ZERO, &mut out);
        assert_eq!(out.len(), 16);
        for (i, light) in out.iter().enumerate() {
            assert_eq!(
                *light,
                [
                    if i % 2 == 0 { 96.0 } else { -96.0 },
                    0.0,
                    0.0,
                    (i % 15 + 1) as f32
                ]
            );
        }
    }

    #[test]
    fn light_falls_off_a_level_per_block() {
        let torch = [[0.0, 0.0, 0.0, 14.0]];
        assert_eq!(level_at([0.0, 0.0, 0.0], &torch), 14.0);
        assert_eq!(level_at([3.0, 4.0, 0.0], &torch), 9.0);
        assert_eq!(level_at([20.0, 0.0, 0.0], &torch), 0.0);
        let two = [[0.0, 0.0, 0.0, 14.0], [10.0, 0.0, 0.0, 15.0]];
        assert_eq!(level_at([8.0, 0.0, 0.0], &two), 13.0);
        assert_eq!(level_at([0.0; 3], &[]), 0.0);
    }

    #[test]
    fn item_luminance() {
        let l = Luminance::from_pairs(&[("minecraft:torch", 14)]);
        assert_eq!(l.of("minecraft:torch"), 14);
        assert_eq!(l.of("minecraft:stone"), 0);
    }
}
