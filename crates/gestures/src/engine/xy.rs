//! Pairs of pad coordinates.

use core::ops::{Add, AddAssign, Div, Mul, Sub};

use libm::{fabsf, hypotf};

/// Holds a point, displacement or velocity, whose unit the name carries.
#[derive(Clone, Copy, Default)]
pub(super) struct Xy {
    pub x: f32,
    pub y: f32,
}

impl Xy {
    pub fn length(self) -> f32 {
        hypotf(self.x, self.y)
    }

    /// Tells whether each component is smaller than its limit.
    pub fn within(self, limit: Xy) -> bool {
        fabsf(self.x) < limit.x && fabsf(self.y) < limit.y
    }
}

impl Add for Xy {
    type Output = Xy;

    fn add(self, other: Xy) -> Xy {
        Xy {
            x: self.x + other.x,
            y: self.y + other.y,
        }
    }
}

impl AddAssign for Xy {
    fn add_assign(&mut self, other: Xy) {
        *self = *self + other;
    }
}

impl Sub for Xy {
    type Output = Xy;

    fn sub(self, other: Xy) -> Xy {
        Xy {
            x: self.x - other.x,
            y: self.y - other.y,
        }
    }
}

impl Mul<f32> for Xy {
    type Output = Xy;

    fn mul(self, factor: f32) -> Xy {
        Xy {
            x: self.x * factor,
            y: self.y * factor,
        }
    }
}

impl Div<f32> for Xy {
    type Output = Xy;

    fn div(self, divisor: f32) -> Xy {
        Xy {
            x: self.x / divisor,
            y: self.y / divisor,
        }
    }
}
