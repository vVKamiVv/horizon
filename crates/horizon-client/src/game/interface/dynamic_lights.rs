//! Horizon Extras' dynamic lights (`horizon_client::dynamic_light`): the light sources near the
//! camera this frame. Nothing is gathered while the extra is off.
use super::{Game, shield};
use glam::DVec3;
use horizon_client::dynamic_light::{self, BURNING, GRID, GridSource, Luminance, Source};

/// The brighter hand (the second wins ties), or fire if it outshines both. Item names
/// borrow the entity's stack; even sources outside the selected MAX need no allocation.
fn brighter<'a>(
    lum: &Luminance,
    items: [Option<&'a str>; 2],
    on_fire: bool,
) -> (u8, Option<&'a str>) {
    let (level, item) = items
        .into_iter()
        .flatten()
        .map(|i| (lum.of(i), Some(i)))
        .max_by_key(|(level, _)| *level)
        .unwrap_or((0, None));
    if on_fire && BURNING > level {
        (BURNING, None)
    } else {
        (level, item.filter(|_| level > 0))
    }
}

impl Game<'_> {
    /// How brightly each item glows, built on first use.
    pub(super) fn luminance(&self) -> &Luminance {
        self.luminance
            .get_or_init(|| Luminance::new(self.res.facts(), self.pack.assets.registry))
    }
    /// Whether this frame gathers dynamic lights: while Horizon Extras' option is on, for
    /// Horizon's own shaders, or a Horizon pack runs, which reads them as `frame.dynamic_lights`.
    pub(super) fn dynamic_lights_wanted(&self) -> bool {
        self.settings.extras.dynamic_lights
            || (self.renderer.as_ref()).is_some_and(|r| r.native_pack_name().is_some())
    }
    /// The player's, mobs' and dropped items' sources in their original order, with borrowed
    /// item names (none for fire). Nothing, including luminance, is visited while disabled.
    pub(super) fn dynamic_light_sources(
        &self,
        alpha: f64,
    ) -> impl Iterator<Item = (Source, Option<&str>)> {
        let lum = self.dynamic_lights_wanted().then(|| self.luminance());
        lum.into_iter().flat_map(move |lum| {
            let player = self.player.as_ref().filter(|p| !p.spectator).map(move |p| {
                let feet = self
                    .previous_position
                    .lerp(p.position, self.clock.camera_fraction());
                let (level, item) = brighter(
                    lum,
                    [
                        self.stack_in(self.selected).map(|s| &*s.item),
                        self.stack_in(shield::OFFHAND_SLOT).map(|s| &*s.item),
                    ],
                    p.fire_ticks > 0,
                );
                (
                    Source {
                        at: DVec3::new(feet.x, feet.y + 1.2, feet.z),
                        level,
                    },
                    item,
                )
            });
            let mobs = self
                .mobs
                .iter()
                .filter(|m| !m.removed)
                .filter_map(move |m| {
                    let (level, item) = brighter(
                        lum,
                        [m.extra.main_hand_id(), m.extra.off_hand_id()],
                        m.fire_ticks > 0,
                    );
                    if level == 0 {
                        return None;
                    }
                    let at = m.previous.lerp(m.position, alpha);
                    Some((
                        Source {
                            at: DVec3::new(at.x, at.y + f64::from(m.height()) * 0.6, at.z),
                            level,
                        },
                        item,
                    ))
                });
            let dropped = self.dropped.iter().filter_map(move |dropped| {
                let (level, item) = brighter(
                    lum,
                    [Some(&*dropped.stack.item), None],
                    dropped.fire_ticks > 0,
                );
                if level == 0 {
                    return None;
                }
                let at = dropped.previous.lerp(dropped.position, alpha);
                Some((
                    Source {
                        at: DVec3::new(at.x, at.y + 0.25, at.z),
                        level,
                    },
                    item,
                ))
            });
            player.into_iter().chain(mobs).chain(dropped)
        })
    }
    /// The nearest MAX sources, without building an intermediate list or owning item names.
    pub(super) fn gather_dynamic_lights(&mut self, camera: DVec3, alpha: f64) {
        if !self.dynamic_lights_wanted() {
            self.dynamic_lights.clear();
            return;
        }
        let _span = horizon_client::spans::guard("pr_light_gather");
        let mut out = std::mem::take(&mut self.dynamic_lights);
        dynamic_light::select_iter(
            self.dynamic_light_sources(alpha).map(|(s, _)| s),
            camera,
            &mut out,
        );
        self.dynamic_lights = out;
        self.fill_dynamic_grid(camera, alpha);
    }

    /// A Horizon pack's dynamic lights' grid (`[frame] dynamic_lights`, `dynamic_light::fill_grid`)
    /// round the camera's block: the nearest `dynamic_light::MAX` sources in their `[[lights]]`
    /// colours, spread through the world's blocks. Rebuilt when they or the camera move on to
    /// another block, and every 10 frames while there are any, for blocks changed round them.
    fn fill_dynamic_grid(&mut self, camera: DVec3, alpha: f64) {
        self.dynamic_grid_fresh = false;
        let Some(renderer) = (self.renderer.as_ref()).filter(|r| r.native_dynamic_light_grid())
        else {
            self.dynamic_grid_key = None;
            return;
        };
        let mut near: Vec<(f64, GridSource)> = self
            .dynamic_light_sources(alpha)
            .map(|(s, item)| {
                // Fire's colour for an entity on fire.
                let color = renderer.light_color(item.unwrap_or("minecraft:fire"));
                let at = s.at.floor().as_ivec3().to_array();
                let source = GridSource {
                    at,
                    level: s.level,
                    color: color.unwrap_or_default(),
                };
                (s.at.distance_squared(camera), source)
            })
            .filter(|(_, s)| s.level > 0)
            .collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        let sources: Vec<GridSource> = (near.into_iter().take(dynamic_light::MAX))
            .map(|(_, s)| s)
            .collect();
        let block = camera.floor().as_ivec3();
        let origin = [block.x, block.y, block.z].map(|v| v - GRID / 2);
        self.dynamic_grid_age += 1;
        let same = self.dynamic_grid_key.as_ref().is_some_and(|k| k.0 == origin && k.1 == sources);
        let blank = self.dynamic_grid_key.as_ref().is_some_and(|k| k.1.is_empty());
        if (same && self.dynamic_grid_age < 10) || (sources.is_empty() && blank) {
            return;
        }
        self.dynamic_grid_age = 0;
        let facts = &self.res.facts().states;
        let world = &self.world;
        let mut cells = std::mem::take(&mut self.dynamic_grid);
        dynamic_light::fill_grid(
            &sources,
            origin,
            |p| {
                let state = world.block(p[0], p[1], p[2]);
                facts.get(state.0 as usize).map_or(0, |f| f.dampening)
            },
            &mut cells,
        );
        self.dynamic_grid = cells;
        self.dynamic_grid_key = Some((origin, sources));
        self.dynamic_grid_fresh = true;
    }
}
