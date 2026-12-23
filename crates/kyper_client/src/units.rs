//! Sim values as the texts players read. Masses are what they are in the sim; lengths read
//! [`LENGTH_SCALE`] times as long, and so does what follows from them. The sim keeps its own
//! lengths because speeds, ranges, the camera and the arena are tuned to them
//! (`docs/PLAN.md` §2.1).

/// How many metres players read for one in the sim: the free ship, 3.8 m long there, reads as 7.6 m,
/// which suits its weight.
const LENGTH_SCALE: f32 = 2.0;

/// `kilograms` with its unit.
pub fn mass(kilograms: f32) -> String {
    format!("{} KG", mass_number(kilograms))
}

/// `kilograms` without its unit, for columns and pairs.
pub fn mass_number(kilograms: f32) -> String {
    rounded(kilograms)
}

/// `metres` in the sim, with its unit.
pub fn length(metres: f32) -> String {
    format!("{} M", length_number(metres))
}

/// `metres` in the sim, without its unit.
pub fn length_number(metres: f32) -> String {
    rounded(metres * LENGTH_SCALE)
}

/// An acceleration in the sim's m/s².
pub fn acceleration(metres_per_second_squared: f32) -> String {
    format!("{} M/S²", rounded(metres_per_second_squared * LENGTH_SCALE))
}

/// `newtons` in the sim, with its unit.
pub fn force(newtons: f32) -> String {
    format!("{} KN", force_number(newtons))
}

/// `newtons` in the sim, without its unit.
pub fn force_number(newtons: f32) -> String {
    rounded(newtons * LENGTH_SCALE / 1000.0)
}

/// A torque in the sim's N·m: a force at a lever, so the length counts twice.
pub fn torque(newton_metres: f32) -> String {
    format!(
        "{} KN·M",
        rounded(newton_metres * LENGTH_SCALE * LENGTH_SCALE / 1000.0)
    )
}

/// One decimal below 10 if it isn't zero, whole numbers from there.
fn rounded(value: f32) -> String {
    let tenths = (value * 10.0).round() / 10.0;
    let shown = match tenths.abs() < 10.0 {
        true => tenths,
        false => value.round(),
    };
    shown.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_as_exact_as_they_are_small() {
        assert_eq!(mass(480.0), "480 KG");
        assert_eq!(mass(3.2), "3.2 KG");
        assert_eq!(mass(16.0), "16 KG");
        assert_eq!(mass(38.4), "38 KG");
        assert_eq!(mass(9.0), "9 KG");
        assert_eq!(mass(9.97), "10 KG");
        assert_eq!(mass(0.0), "0 KG");
    }

    #[test]
    fn lengths_read_larger_and_what_follows_from_them_too() {
        assert_eq!(length(3.26), "6.5 M");
        assert_eq!(length(50.0), "100 M");
        assert_eq!(acceleration(25.0), "50 M/S²");
        assert_eq!(force(15_000.0), "30 KN");
        assert_eq!(torque(25_000.0), "100 KN·M");
    }
}
