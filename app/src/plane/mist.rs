//! Mist: at the ictus of a locked beat a fan of small discs flies up from the plane and falls back,
//! in the hand's colour, on a known one in the known colour. Its random numbers come from the
//! beat's id, so the same music gives the same mist on every run.

use super::colours::Scenes;
use super::layout::Layout;
use crate::batch::Batch;

/// How long a burst lasts, in seconds.
const SECS: f32 = 0.34;
/// Discs at no strength, and the extra at full strength.
const COUNT: f32 = 3.0;
const COUNT_HARD: f32 = 6.0;
/// A disc's radius at its start, and the extra at full strength, in px.
const RADIUS: f32 = 3.5;
const RADIUS_HARD: f32 = 6.0;
/// The fan's half angle in radians.
const FAN: f32 = 1.25;
/// The slowest and fastest start in px a second, and how strength scales them.
const SPEED: (f32, f32) = (170.0, 340.0);
const SPEED_SOFT: f32 = 0.55;
const SPEED_HARD: f32 = 0.65;
/// Half the fall's acceleration in px a second squared.
const FALL: f32 = 1500.0;
/// The discs start this far above the plane and are drawn only while higher than `LOW`.
const START: f32 = 6.0;
const LOW: f32 = 2.0;
/// At most this many bursts live at once; the oldest goes first.
const BURSTS: usize = 4;

/// A beat that sends mist.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Burst {
    /// Where the hand landed: stage x at rest.
    pub x: f32,
    /// Seconds since then.
    pub age: f32,
    pub strength: f32,
    /// A known one.
    pub known: bool,
    /// The beat's id: the seed.
    pub id: u64,
}

/// The bursts that fly, with the reaction's share each had at its birth.
#[derive(Debug, Clone, PartialEq)]
pub struct Mist {
    bursts: Vec<(Burst, f32)>,
}

/// One disc of a burst: its angle and start speed.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Puff {
    angle: f32,
    speed: f32,
}

/// Numbers from a seed, the same on every run.
struct Seeded(u64);

impl Seeded {
    fn new(seed: u64) -> Self {
        // Splitmix's step, so that neighbouring seeds start far apart.
        let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        Self((z ^ (z >> 31)) | 1)
    }

    /// Between `low` and `high`.
    fn between(&mut self, low: f32, high: f32) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        let unit = (self.0 >> 40) as f32 / (1u64 << 24) as f32;
        low + (high - low) * unit
    }
}

/// The discs of `burst`.
fn puffs(burst: &Burst) -> impl Iterator<Item = Puff> {
    let s = burst.strength;
    let mut seeded = Seeded::new(burst.id.wrapping_mul(7).wrapping_add(3));
    let n = (COUNT + COUNT_HARD * s) as usize;
    (0..n).map(move |_| {
        let angle = seeded.between(-FAN, FAN);
        let speed = seeded.between(SPEED.0, SPEED.1) * (SPEED_SOFT + SPEED_HARD * s);
        Puff { angle, speed }
    })
}

/// Where a puff is `age` seconds after the beat: x from its start, height above the plane.
fn place(puff: Puff, age: f32) -> (f32, f32) {
    let (sin, cos) = puff.angle.sin_cos();
    (
        sin * puff.speed * age,
        START + cos * puff.speed * age - FALL * age * age,
    )
}

impl Mist {
    pub fn new() -> Self {
        Self {
            bursts: Vec::with_capacity(BURSTS),
        }
    }

    /// On by `dt` seconds; `burst` landed in this step. `share` is the reaction's share.
    pub fn step(&mut self, dt: f32, burst: Option<Burst>, share: f32) {
        for (burst, _) in &mut self.bursts {
            burst.age += dt;
        }
        self.bursts.retain(|(burst, _)| burst.age < SECS);
        if let Some(burst) = burst.filter(|b| share > 0.0 && b.age < SECS) {
            if self.bursts.len() == BURSTS {
                self.bursts.remove(0);
            }
            self.bursts.push((burst, share));
        }
    }

    /// Every disc to draw now: centre, radius and whether it has the known colour.
    fn discs(&self, layout: Layout) -> impl Iterator<Item = ((f32, f32), f32, bool)> + '_ {
        self.bursts.iter().flat_map(move |&(burst, share)| {
            let radius = (RADIUS + RADIUS_HARD * burst.strength) * (1.0 - burst.age / SECS) * share;
            puffs(&burst).filter_map(move |puff| {
                let (dx, height) = place(puff, burst.age);
                let centre = (layout.x(burst.x) + dx, layout.plane() - height);
                (height > LOW).then_some((centre, radius, burst.known))
            })
        })
    }

    /// Puts the discs into `batch`, in the hand's colour at `energy` or the known colour.
    pub fn draw<'a>(
        &self,
        batch: &mut Batch,
        layout: Layout,
        scenes: impl Into<Scenes<'a>>,
        energy: f32,
    ) {
        let scenes = scenes.into();
        let (plain, known) = (scenes.ink(|s| s.hand(energy)), scenes.ink(|s| s.known));
        for (centre, radius, one) in self.discs(layout) {
            batch.disc(centre, radius, 0.0, if one { known } else { plain });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plane::colours::derive;

    const REST: Layout = Layout { dx: 0.0, dy: 0.0 };

    fn burst(id: u64, strength: f32, known: bool) -> Burst {
        Burst {
            x: 800.0,
            age: 0.0,
            strength,
            known,
            id,
        }
    }

    /// A mist of one burst, `age` seconds old.
    fn mist(b: Burst, age: f32, share: f32) -> Mist {
        let mut mist = Mist::new();
        mist.step(0.0, Some(b), share);
        mist.step(age, None, share);
        mist
    }

    #[test]
    fn a_puff_flies_up_and_falls_back() {
        let puff = Puff {
            angle: 0.5,
            speed: 300.0,
        };
        let height = |age| place(puff, age).1;
        assert_eq!(height(0.0), START);
        // Highest where the climb meets the fall: cos * speed / (2 * FALL).
        let top = 0.5_f32.cos() * 300.0 / (2.0 * FALL);
        assert!(height(top) > height(top - 0.03) && height(top) > height(top + 0.03));
        // x keeps its side and grows evenly.
        let x = |age| place(puff, age).0;
        assert!((x(0.1) - 0.5_f32.sin() * 300.0 * 0.1).abs() < 1e-3);
        assert!((x(0.2) - 2.0 * x(0.1)).abs() < 1e-3);
        let left = Puff {
            angle: -0.5,
            ..puff
        };
        assert!(place(left, 0.1).0 < 0.0);
    }

    #[test]
    fn the_numbers_are_marsaglia_s_xorshift64() {
        // Marsaglia's xorshift64 with the shifts 13, 7, 17 from the seed of his paper.
        let mut seeded = Seeded(88_172_645_463_325_292);
        for state in [
            0x7969_097f_ef8b_1f98_u64,
            0xaa39_5ba6_4e2e_efa7,
            0x92c1_a0bc_238d_bbb8,
        ] {
            seeded.between(0.0, 1.0);
            assert_eq!(seeded.0, state);
        }
    }

    #[test]
    fn the_fan_and_the_speeds_stay_in_their_ranges() {
        for id in 0..200 {
            for s in [0.0, 0.5, 1.0] {
                let b = burst(id, s, false);
                let all: Vec<Puff> = puffs(&b).collect();
                assert_eq!(all.len(), (COUNT + COUNT_HARD * s) as usize);
                let scale = SPEED_SOFT + SPEED_HARD * s;
                for p in all {
                    assert!(p.angle.abs() <= FAN, "{p:?}");
                    let range = SPEED.0 * scale - 1e-3..=SPEED.1 * scale + 1e-3;
                    assert!(range.contains(&p.speed), "{p:?}");
                }
            }
        }
    }

    #[test]
    fn the_fan_is_used_to_both_sides() {
        let angles: Vec<f32> = (0..50)
            .flat_map(|id| puffs(&burst(id, 1.0, false)).map(|p| p.angle))
            .collect();
        assert!(angles.iter().any(|a| *a < -1.0) && angles.iter().any(|a| *a > 1.0));
        let speeds: Vec<f32> = (0..50)
            .flat_map(|id| puffs(&burst(id, 0.0, false)).map(|p| p.speed))
            .collect();
        let scale = SPEED_SOFT;
        assert!(speeds.iter().any(|v| *v < SPEED.0 * scale + 10.0));
        assert!(speeds.iter().any(|v| *v > SPEED.1 * scale - 10.0));
    }

    #[test]
    fn the_same_beat_gives_the_same_mist_and_another_a_different_one() {
        let of = |id| puffs(&burst(id, 0.7, false)).collect::<Vec<_>>();
        assert_eq!(of(12), of(12));
        assert_ne!(of(12), of(13));
    }

    #[test]
    fn stronger_beats_send_more_and_larger_discs() {
        for (s, n) in [(0.0, 3), (1.0, 9)] {
            let m = mist(burst(4, s, false), 0.0, 1.0);
            let discs: Vec<_> = m.discs(REST).collect();
            assert_eq!(discs.len(), n);
            assert!(discs.iter().all(|d| d.1 == RADIUS + RADIUS_HARD * s));
        }
        // They shrink to nothing over their time.
        let late = mist(burst(4, 1.0, false), SECS / 2.0, 1.0);
        assert!(late
            .discs(REST)
            .all(|d| (d.1 - (RADIUS + RADIUS_HARD) / 2.0).abs() < 1e-4));
    }

    #[test]
    fn it_is_gone_after_its_time() {
        let mut m = mist(burst(4, 1.0, false), SECS - 0.01, 1.0);
        m.step(0.01, None, 1.0);
        assert!(m.bursts.is_empty());
        // A burst told too late does not start.
        let mut late = Mist::new();
        let b = Burst {
            age: SECS,
            ..burst(4, 1.0, false)
        };
        late.step(0.0, Some(b), 1.0);
        assert!(late.bursts.is_empty());
    }

    #[test]
    fn nothing_is_drawn_below_the_plane() {
        let layout = Layout { dx: 5.0, dy: 9.0 };
        for id in 0..100 {
            for age in [0.0, 0.05, 0.1, 0.2, 0.3, 0.33] {
                let m = mist(burst(id, 1.0, false), age, 1.0);
                for (centre, _, _) in m.discs(layout) {
                    assert!(centre.1 < layout.plane() - LOW, "{id} {age}: {centre:?}");
                }
            }
        }
        // Late in its time most of it has fallen back.
        let early = mist(burst(1, 1.0, false), 0.05, 1.0).discs(REST).count();
        let late = mist(burst(1, 1.0, false), 0.33, 1.0).discs(REST).count();
        assert!(late < early);
    }

    #[test]
    fn each_disc_sits_where_its_puff_flew() {
        let (b, age) = (burst(3, 1.0, false), 0.1);
        let discs: Vec<_> = mist(b, age, 1.0).discs(REST).map(|d| d.0).collect();
        let flown: Vec<_> = puffs(&b)
            .map(|puff| place(puff, age))
            .filter(|&(_, height)| height > LOW)
            .map(|(dx, height)| (REST.x(b.x) + dx, REST.plane() - height))
            .collect();
        assert!(flown.iter().any(|c| c.0 != REST.x(b.x)), "{flown:?}");
        assert_eq!(discs, flown);
    }

    #[test]
    fn the_mist_rises_from_the_ictus_and_moves_with_the_stage() {
        let b = burst(2, 1.0, false);
        let at = |layout: Layout| {
            let m = mist(b, 0.0, 1.0);
            let centre = m.discs(layout).next().unwrap().0;
            centre
        };
        assert_eq!(at(REST), (800.0, REST.plane() - START));
        let moved = Layout { dx: 11.0, dy: -7.0 };
        assert_eq!(at(moved), (811.0, moved.plane() - START));
    }

    #[test]
    fn the_mist_has_both_scenes_colours() {
        let (old, new) = (
            derive(None),
            derive(Some(&crate::status::Colors {
                primary: Some([40, 80, 200]),
                ..Default::default()
            })),
        );
        let m = mist(burst(2, 1.0, false), 0.0, 1.0);
        let mut batch = Batch::default();
        let scenes = Scenes {
            old: &old,
            new: &new,
        };
        m.draw(&mut batch, REST, scenes, 0.3);
        let solid = |[r, g, b]: [u8; 3]| [r, g, b, 255];
        let (outside, inside) = (solid(old.hand(0.3)), solid(new.hand(0.3)));
        assert!(!batch.vertices().is_empty() && outside != inside);
        assert!(batch
            .vertices()
            .iter()
            .all(|v| (v.old, v.new) == (outside, inside)));
    }

    #[test]
    fn a_known_one_has_the_known_colour_else_the_hand_s() {
        use crate::batch::tests::top;
        let scene = derive(None);
        for (known, colour) in [(true, scene.known), (false, scene.hand(0.3))] {
            let m = mist(burst(2, 1.0, known), 0.0, 1.0);
            let mut batch = Batch::default();
            m.draw(&mut batch, REST, &scene, 0.3);
            let (centre, _, _) = m.discs(REST).next().unwrap();
            let [r, g, b] = colour;
            assert_eq!(top(&batch, centre), Some([r, g, b, 255]), "{known}");
        }
    }

    #[test]
    fn subtle_is_half_the_size_and_off_is_none() {
        let half = mist(burst(2, 1.0, false), 0.0, 0.5);
        assert!(half
            .discs(REST)
            .all(|d| d.1 == (RADIUS + RADIUS_HARD) / 2.0));
        let off = mist(burst(2, 1.0, false), 0.0, 0.0);
        assert_eq!(off.discs(REST).count(), 0);
    }

    #[test]
    fn at_most_bursts_live() {
        let mut m = Mist::new();
        for id in 0..BURSTS as u64 + 2 {
            m.step(0.01, Some(burst(id, 1.0, false)), 1.0);
        }
        assert_eq!(m.bursts.len(), BURSTS);
        assert_eq!(m.bursts[0].0.id, 2, "the oldest went first");
    }
}
