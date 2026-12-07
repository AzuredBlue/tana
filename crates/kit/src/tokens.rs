//! Material 3 design tokens the components are built from:
//! the colour roles of a scheme, the shape scale, state-layer opacities and the type scale.
//! Springs live next to the animation code, as `ui::Motion`.

use crate::paint::Color;
use crate::text::{TextStyle, Weight};

/// The colour roles of one M3 scheme. The app fills it from its theme; components only read roles.
#[derive(Clone, Copy)]
pub struct Palette {
    pub primary: Color,
    pub on_primary: Color,
    pub primary_container: Color,
    pub on_primary_container: Color,
    pub secondary: Color,
    pub on_secondary: Color,
    pub secondary_container: Color,
    pub on_secondary_container: Color,
    pub tertiary: Color,
    pub on_tertiary: Color,
    pub tertiary_container: Color,
    pub on_tertiary_container: Color,
    pub error: Color,
    pub on_error: Color,
    pub error_container: Color,
    pub on_error_container: Color,
    pub surface: Color,
    pub on_surface: Color,
    pub on_surface_variant: Color,
    pub surface_container_lowest: Color,
    pub surface_container_low: Color,
    pub surface_container: Color,
    pub surface_container_high: Color,
    pub surface_container_highest: Color,
    pub outline: Color,
    pub outline_variant: Color,
    pub inverse_surface: Color,
    pub inverse_on_surface: Color,
    pub inverse_primary: Color,
    pub scrim: Color,
}

impl Palette {
    /// Every role blended `t` of the way from `self` to `o` (a scheme change in progress).
    pub fn lerp(&self, o: &Palette, t: f32) -> Palette {
        let m = |a: Color, b: Color| a.lerp(b, t);
        Palette {
            primary: m(self.primary, o.primary),
            on_primary: m(self.on_primary, o.on_primary),
            primary_container: m(self.primary_container, o.primary_container),
            on_primary_container: m(self.on_primary_container, o.on_primary_container),
            secondary: m(self.secondary, o.secondary),
            on_secondary: m(self.on_secondary, o.on_secondary),
            secondary_container: m(self.secondary_container, o.secondary_container),
            on_secondary_container: m(self.on_secondary_container, o.on_secondary_container),
            tertiary: m(self.tertiary, o.tertiary),
            on_tertiary: m(self.on_tertiary, o.on_tertiary),
            tertiary_container: m(self.tertiary_container, o.tertiary_container),
            on_tertiary_container: m(self.on_tertiary_container, o.on_tertiary_container),
            error: m(self.error, o.error),
            on_error: m(self.on_error, o.on_error),
            error_container: m(self.error_container, o.error_container),
            on_error_container: m(self.on_error_container, o.on_error_container),
            surface: m(self.surface, o.surface),
            on_surface: m(self.on_surface, o.on_surface),
            on_surface_variant: m(self.on_surface_variant, o.on_surface_variant),
            surface_container_lowest: m(self.surface_container_lowest, o.surface_container_lowest),
            surface_container_low: m(self.surface_container_low, o.surface_container_low),
            surface_container: m(self.surface_container, o.surface_container),
            surface_container_high: m(self.surface_container_high, o.surface_container_high),
            surface_container_highest: m(self.surface_container_highest, o.surface_container_highest),
            outline: m(self.outline, o.outline),
            outline_variant: m(self.outline_variant, o.outline_variant),
            inverse_surface: m(self.inverse_surface, o.inverse_surface),
            inverse_on_surface: m(self.inverse_on_surface, o.inverse_on_surface),
            inverse_primary: m(self.inverse_primary, o.inverse_primary),
            scrim: m(self.scrim, o.scrim),
        }
    }

    /// Every role the same colour (tests).
    pub fn flat(c: Color) -> Palette {
        Palette {
            primary: c,
            on_primary: c,
            primary_container: c,
            on_primary_container: c,
            secondary: c,
            on_secondary: c,
            secondary_container: c,
            on_secondary_container: c,
            tertiary: c,
            on_tertiary: c,
            tertiary_container: c,
            on_tertiary_container: c,
            error: c,
            on_error: c,
            error_container: c,
            on_error_container: c,
            surface: c,
            on_surface: c,
            on_surface_variant: c,
            surface_container_lowest: c,
            surface_container_low: c,
            surface_container: c,
            surface_container_high: c,
            surface_container_highest: c,
            outline: c,
            outline_variant: c,
            inverse_surface: c,
            inverse_on_surface: c,
            inverse_primary: c,
            scrim: c,
        }
    }
}

/// The M3 shape scale (corner radii in dp). "Full" is `height / 2`, computed where it is used.
/// Menus use `EXTRA_LARGE` (28), containers and cards `LARGE_INCREASED` (20), posters `MEDIUM`.
pub mod shape {
    pub const NONE: f32 = 0.0;
    pub const EXTRA_SMALL: f32 = 4.0;
    pub const SMALL: f32 = 8.0;
    pub const MEDIUM: f32 = 12.0;
    pub const LARGE: f32 = 16.0;
    pub const LARGE_INCREASED: f32 = 20.0;
    pub const EXTRA_LARGE: f32 = 28.0;
    pub const EXTRA_LARGE_INCREASED: f32 = 32.0;
    pub const EXTRA_EXTRA_LARGE: f32 = 48.0;

    /// Corner radii `[tl, tr, br, bl]` of item `i` of `n` in a vertical connected list: the first
    /// has `outer` corners on top, the last at the bottom, every other corner is `inner`.
    pub fn connected(i: usize, n: usize, outer: f32, inner: f32) -> [f32; 4] {
        let (top, bottom) = (if i == 0 { outer } else { inner }, if i + 1 >= n { outer } else { inner });
        [top, top, bottom, bottom]
    }
}

/// State-layer and disabled opacities.
pub mod state {
    pub const HOVER: f32 = 0.08;
    pub const FOCUS: f32 = 0.10;
    pub const PRESSED: f32 = 0.10;
    pub const DRAGGED: f32 = 0.16;
    pub const DISABLED_CONTENT: f32 = 0.38;
    pub const DISABLED_CONTAINER: f32 = 0.10;
    /// Black scrim behind modal surfaces.
    pub const SCRIM: f32 = 0.32;
}

/// A text style and its line height.
#[derive(Clone, Copy)]
pub struct Ty {
    pub s: TextStyle,
    pub lh: f32,
}

impl Ty {
    pub const fn new(weight: Weight, size: f32, lh: f32, tracking: f32) -> Ty {
        Ty { s: TextStyle::new(weight, size).tracked(tracking), lh }
    }
    /// Same size and line, weight 600.
    pub const fn semibold(self) -> Ty {
        Ty { s: self.s.weighted(Weight::SemiBold), lh: self.lh }
    }
    /// The emphasized variant: same size, line and tracking, a heavier weight.
    pub const fn emphasized(self) -> Ty {
        let w = match self.s.weight {
            Weight::Regular => Weight::Medium,
            _ => Weight::Bold,
        };
        Ty { s: self.s.weighted(w), lh: self.lh }
    }
}

/// The M3 type scale (Inter stands in for Roboto Flex). Medium is 500, Bold 700.
pub mod ty {
    use super::Ty;
    use crate::text::Weight::{Medium, Regular};

    pub const DISPLAY_LARGE: Ty = Ty::new(Regular, 57.0, 64.0, -0.25);
    pub const DISPLAY_MEDIUM: Ty = Ty::new(Regular, 45.0, 52.0, 0.0);
    pub const DISPLAY_SMALL: Ty = Ty::new(Regular, 36.0, 44.0, 0.0);
    pub const HEADLINE_LARGE: Ty = Ty::new(Regular, 32.0, 40.0, 0.0);
    pub const HEADLINE_MEDIUM: Ty = Ty::new(Regular, 28.0, 36.0, 0.0);
    pub const HEADLINE_SMALL: Ty = Ty::new(Regular, 24.0, 32.0, 0.0);
    pub const TITLE_LARGE: Ty = Ty::new(Regular, 22.0, 28.0, 0.0);
    pub const TITLE_MEDIUM: Ty = Ty::new(Medium, 16.0, 24.0, 0.15);
    pub const TITLE_SMALL: Ty = Ty::new(Medium, 14.0, 20.0, 0.1);
    pub const BODY_LARGE: Ty = Ty::new(Regular, 16.0, 24.0, 0.5);
    pub const BODY_MEDIUM: Ty = Ty::new(Regular, 14.0, 20.0, 0.25);
    pub const BODY_SMALL: Ty = Ty::new(Regular, 12.0, 16.0, 0.4);
    pub const LABEL_LARGE: Ty = Ty::new(Medium, 14.0, 20.0, 0.1);
    pub const LABEL_MEDIUM: Ty = Ty::new(Medium, 12.0, 16.0, 0.5);
    pub const LABEL_SMALL: Ty = Ty::new(Medium, 11.0, 16.0, 0.5);
}
