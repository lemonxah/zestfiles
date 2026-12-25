pub const PIXELS_PER_STEP: f32 = 60.0;
const ROUNDING: f32 = 0.001;
const MOST: f32 = 1000.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Steps {
    rest: f32,
}

impl Steps {
    pub fn take(&mut self, by: f32) -> i32 {
        if !by.is_finite() || by == 0.0 {
            return 0;
        }
        if self.rest * by < 0.0 {
            self.rest = 0.0;
        }
        self.rest += by;
        let steps = (self.rest + by.signum() * ROUNDING).trunc();
        self.rest -= steps;
        steps.clamp(-MOST, MOST) as i32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn taken(parts: &[f32]) -> Vec<i32> {
        let mut steps = Steps::default();
        parts.iter().map(|part| steps.take(*part)).collect()
    }

    #[test]
    fn small_parts_add_up_to_a_step() {
        assert_eq!(taken(&[0.25; 8]), [0, 0, 0, 1, 0, 0, 0, 1]);
        assert_eq!(taken(&[-0.1; 10]).iter().sum::<i32>(), -1);
        assert_eq!(taken(&[1.0, 1.0, -1.0]), [1, 1, -1]);
        assert_eq!(taken(&[2.5, 0.5]), [2, 1]);
    }

    #[test]
    fn turning_back_starts_again() {
        assert_eq!(taken(&[0.9, -0.5, -0.5, 0.2]), [0, 0, -1, 0]);
    }

    #[test]
    fn odd_values_do_nothing() {
        assert_eq!(
            taken(&[0.0, f32::NAN, f32::INFINITY, 0.6, 0.4]),
            [0, 0, 0, 0, 1]
        );
        assert_eq!(taken(&[f32::MAX]), [1000]);
    }
}
