//! The colors that the lights of Direct3D give to a corner, as DirectX 6 had them.

use crate::matrix::{Matrix, moved, turned};

type Vector = [f32; 3];

fn dot(first: Vector, second: Vector) -> f32 {
    first.iter().zip(second).map(|(first, second)| first * second).sum()
}

fn minus(first: Vector, second: Vector) -> Vector {
    std::array::from_fn(|at| first[at] - second[at])
}

/// The same direction with the length one. What has no length stays so.
fn unit(vector: Vector) -> Vector {
    let length = dot(vector, vector).sqrt();
    if length > 0.0 { vector.map(|side| side / length) } else { [0.0; 3] }
}

/// How a surface answers to light: each color as red, green, blue and how opaque it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Material {
    pub diffuse: [f32; 4],
    pub ambient: [f32; 4],
    pub specular: [f32; 4],
    pub emissive: [f32; 4],
    /// How small the bright spot is. With zero there is none.
    pub power: f32,
}

impl Material {
    /// From the numbers of `D3DMATERIAL` after its size.
    #[must_use]
    pub fn new(numbers: &[u32; 17]) -> Self {
        let color = |start: usize| std::array::from_fn(|at| f32::from_bits(numbers[start + at]));
        Self {
            diffuse: color(0),
            ambient: color(4),
            specular: color(8),
            emissive: color(12),
            power: f32::from_bits(numbers[16]),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// From a place to every side, up to its range.
    Point,
    /// From a place to one side, in a cone.
    Spot,
    /// From one side, everywhere.
    Directional,
    /// From the side of a place, everywhere.
    Parallel,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Light {
    pub kind: Kind,
    pub color: Vector,
    pub position: Vector,
    pub direction: Vector,
    pub range: f32,
    /// How the light of a cone gets weaker from the inner angle to the outer one.
    pub falloff: f32,
    /// How much light there is at the end of the range, and how much more nearer to the light.
    pub attenuation: Vector,
    /// The inner and the outer angles of the cone.
    pub angles: [f32; 2],
    pub has_shine: bool,
}

impl Light {
    /// How many numbers `D3DLIGHT2` has after its size. The last one is not in `D3DLIGHT`.
    pub const NUMBERS: usize = 19;

    /// From these numbers. There is none if the light is off or of a kind that does not exist.
    #[must_use]
    pub fn new(numbers: &[u32; Self::NUMBERS]) -> Option<Self> {
        const ACTIVE: u32 = 1;
        const NO_SHINE: u32 = 2;
        let vector = |start: usize| std::array::from_fn(|at| f32::from_bits(numbers[start + at]));
        let number = |at: usize| f32::from_bits(numbers[at]);
        let kind = match numbers[0] {
            1 => Kind::Point,
            2 => Kind::Spot,
            3 => Kind::Directional,
            4 => Kind::Parallel,
            _ => return None,
        };
        (numbers[18] & ACTIVE != 0).then(|| Self {
            kind,
            color: vector(1),
            position: vector(5),
            direction: vector(8),
            range: number(11),
            falloff: number(12),
            attenuation: vector(13),
            angles: [number(16), number(17)],
            has_shine: numbers[18] & NO_SHINE == 0,
        })
    }

    /// The same light where the matrix puts it.
    #[must_use]
    pub fn moved(self, matrix: &Matrix) -> Self {
        Self { position: moved(self.position, matrix), direction: turned(self.direction, matrix), ..self }
    }

    /// Where the light is, as seen from a point, and how much of it gets there.
    fn reach(&self, point: Vector) -> Option<(Vector, f32)> {
        match self.kind {
            Kind::Directional => return Some((unit(self.direction.map(|side| -side)), 1.0)),
            Kind::Parallel => return Some((unit(self.position), 1.0)),
            Kind::Point | Kind::Spot => {}
        }
        let way = minus(self.position, point);
        // One at the light, and zero at the end of its range.
        let near = (self.range - dot(way, way).sqrt()) / self.range;
        if near.is_nan() || near <= 0.0 {
            return None;
        }
        let [least, straight, square] = self.attenuation;
        let strength = least + near * straight + near * near * square;
        let way = unit(way);
        if self.kind == Kind::Point {
            return Some((way, strength));
        }
        let [inner, outer] = self.angles.map(|angle| (angle / 2.0).cos());
        let inside = dot(way.map(|side| -side), unit(self.direction));
        let share = if inside > inner {
            1.0
        } else if inside <= outer {
            return None;
        } else {
            ((inside - outer) / (inner - outer)).powf(self.falloff)
        };
        Some((way, strength * share))
    }
}

/// A surface and the lights around it, all of them as the eye sees them, from zero to the front.
pub struct Lighting {
    pub material: Material,
    /// The light that comes from everywhere, as a color of Direct3D.
    pub ambient: u32,
    pub lights: Vec<Light>,
}

impl Lighting {
    /// The color and the shine of a corner in this place, turned to this side.
    #[must_use]
    pub fn color(&self, place: Vector, normal: Vector) -> (u32, u32) {
        let normal = unit(normal);
        let (mut diffuse, mut specular) = ([0.0; 3], [0.0; 3]);
        for light in &self.lights {
            let Some((way, strength)) = light.reach(place) else { continue };
            let facing = dot(way, normal);
            if facing <= 0.0 {
                continue;
            }
            let add = |to: &mut Vector, amount: f32| {
                for (to, color) in to.iter_mut().zip(light.color) {
                    *to += color * amount;
                }
            };
            add(&mut diffuse, facing.min(1.0) * strength);
            let half = dot(normal, unit(minus(way, unit(place))));
            if light.has_shine && self.material.power > 0.0 && half > 0.0 {
                add(&mut specular, half.powf(self.material.power) * strength);
            }
        }
        let [blue, green, red, _] = self.ambient.to_le_bytes().map(|part| f32::from(part) / 255.0);
        let ambient = [red, green, blue];
        let material = &self.material;
        let color = std::array::from_fn(|at| {
            material.emissive[at] + material.ambient[at] * ambient[at] + material.diffuse[at] * diffuse[at]
        });
        let shine = std::array::from_fn(|at| material.specular[at] * specular[at]);
        (packed(color, material.diffuse[3]), packed(shine, 1.0))
    }
}

/// A color of Direct3D from its parts, where one is all. Not with `round`, which goes wrong with the precision that
/// games give to the numbers of the processor.
fn packed([red, green, blue]: Vector, opacity: f32) -> u32 {
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "it is inside the range")]
    let part = |value: f32| (value.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    u32::from_le_bytes([part(blue), part(green), part(red), part(opacity)])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::matrix::IDENTITY;

    const WHITE: [f32; 4] = [1.0; 4];
    const NONE: [f32; 4] = [0.0; 4];

    fn plain() -> Material {
        Material { diffuse: WHITE, ambient: WHITE, specular: WHITE, emissive: NONE, power: 0.0 }
    }

    fn lamp(kind: Kind) -> Light {
        Light {
            kind,
            color: [1.0, 0.5, 0.0],
            position: [0.0, 0.0, 0.0],
            direction: [0.0, 0.0, 1.0],
            range: 100.0,
            falloff: 1.0,
            attenuation: [0.0, 1.0, 0.0],
            angles: [1.0, 2.0],
            has_shine: true,
        }
    }

    fn lit(material: Material, ambient: u32, light: Light, place: Vector, normal: Vector) -> (u32, u32) {
        Lighting { material, ambient, lights: vec![light] }.color(place, normal)
    }

    #[test]
    fn a_side_turned_to_the_light_has_its_color_and_the_other_side_only_the_ambient_one() {
        let light = lamp(Kind::Directional);
        assert_eq!(lit(plain(), 0, light, [0.0, 0.0, 10.0], [0.0, 0.0, -2.0]).0, 0xFFFF_8000);
        assert_eq!(lit(plain(), 0x0020_2020, light, [0.0, 0.0, 10.0], [0.0, 0.0, 1.0]).0, 0xFF20_2020);
    }

    #[test]
    fn a_point_of_light_gets_weaker_up_to_its_range() {
        let light = lamp(Kind::Point);
        let red = |far: f32| lit(plain(), 0, light, [0.0, 0.0, far], [0.0, 0.0, -1.0]).0 >> 16 & 0xFF;
        assert_eq!((red(25.0), red(50.0), red(100.0), red(500.0)), (191, 128, 0, 0));
    }

    #[test]
    fn a_light_without_range_lights_nothing() {
        let light = Light { range: 0.0, ..lamp(Kind::Point) };
        assert_eq!(lit(plain(), 0, light, [0.0; 3], [0.0, 0.0, -1.0]).0, 0xFF00_0000);
    }

    #[test]
    fn a_cone_lights_only_what_is_in_front_of_it() {
        let light = lamp(Kind::Spot);
        let color = |across: f32| lit(plain(), 0, light, [across, 0.0, 10.0], [0.0, 0.0, -1.0]).0 & 0xFF_FFFF;
        assert!(color(0.0) > 0);
        assert_eq!(color(40.0), 0);
    }

    #[test]
    fn a_bright_spot_needs_a_power() {
        let light = lamp(Kind::Directional);
        let shine = |power| lit(Material { power, ..plain() }, 0, light, [0.0, 0.0, 10.0], [0.0, 0.0, -1.0]).1;
        assert_eq!((shine(0.0), shine(16.0)), (0xFF00_0000, 0xFFFF_8000));
    }

    #[test]
    fn a_light_that_is_off_is_not_there() {
        let mut numbers = [0; Light::NUMBERS];
        numbers[0] = 1;
        assert_eq!(Light::new(&numbers), None);
        numbers[18] = 1;
        assert_eq!(Light::new(&numbers).map(|light| light.kind), Some(Kind::Point));
        numbers[0] = 9;
        assert_eq!(Light::new(&numbers), None);
    }

    #[test]
    fn moving_a_light_does_not_turn_it() {
        let mut matrix = IDENTITY;
        matrix[12] = 5.0;
        let light = lamp(Kind::Spot).moved(&matrix);
        assert_eq!((light.position, light.direction), ([5.0, 0.0, 0.0], [0.0, 0.0, 1.0]));
    }
}
