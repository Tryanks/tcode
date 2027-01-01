/// Straight-alpha sRGB. Each channel is in the range 0..=255.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}
impl Color {
    pub const TRANSPARENT: Self = Self::rgba(0, 0, 0, 0);
    pub const WHITE: Self = Self::rgb(255, 255, 255);
    pub const BLACK: Self = Self::rgb(0, 0, 0);
    pub const RED: Self = Self::rgb(255, 0, 0);
    pub const GREEN: Self = Self::rgb(0, 255, 0);
    pub const BLUE: Self = Self::rgb(0, 0, 255);
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self::rgba(r, g, b, 255)
    }
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }
    /// Scale an existing opacity by a factor between zero and one.
    pub fn opacity(self, factor: f32) -> Self {
        Self {
            a: (self.a as f32 * factor.clamp(0., 1.)).round() as u8,
            ..self
        }
    }
    /// Decode 0xRRGGBB with full opacity.
    pub const fn hex(v: u32) -> Self {
        Self::rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
    }
    /// Decode 0xRRGGBBAA.
    pub const fn hex_alpha(v: u32) -> Self {
        let [r, g, b, a] = v.to_be_bytes();
        Self::rgba(r, g, b, a)
    }
    /// Replace alpha with an opacity from zero to one.
    pub fn alpha(self, alpha: f32) -> Self {
        Self {
            a: byte(alpha),
            ..self
        }
    }
    /// Hue is measured in turns and wraps in both directions. Saturation,
    /// lightness and alpha are fractions clamped to the unit interval.
    pub fn hsla(hue: f32, saturation: f32, lightness: f32, alpha: f32) -> Self {
        let h = hue.rem_euclid(1.) * 12.;
        let l = lightness.clamp(0., 1.);
        let a = saturation.clamp(0., 1.) * l.min(1. - l);
        let channel = |n: f32| {
            let k = (n + h) % 12.;
            byte(l - a * (k - 3.).min(9. - k).clamp(-1., 1.))
        };
        Self::rgba(channel(0.), channel(8.), channel(4.), byte(alpha))
    }
    /// Hue in turns, saturation and lightness. Gray has hue zero.
    pub fn hsl(self) -> (f32, f32, f32) {
        let [r, g, b] = [self.r, self.g, self.b].map(f32::from);
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let span = max - min;
        let sum = max + min;
        let lightness = sum / 510.;
        if span == 0. {
            return (0., 0., lightness);
        }
        let hue = if max == r {
            (g - b) / span
        } else if max == g {
            (b - r) / span + 2.
        } else {
            (r - g) / span + 4.
        };
        (
            (hue / 6.).rem_euclid(1.),
            span / sum.min(510. - sum),
            lightness,
        )
    }

    /// Composite a foreground over this background in sRGB. The result
    /// keeps the combined alpha, even if both colors are translucent.
    pub fn blend(self, foreground: Self) -> Self {
        if foreground.a == 0 {
            return self;
        }
        let over = u32::from(foreground.a) * 255;
        let under = u32::from(self.a) * (255 - u32::from(foreground.a));
        let sum = over + under;
        let channel =
            |bg: u8, fg: u8| ((u32::from(bg) * under + u32::from(fg) * over + sum / 2) / sum) as u8;
        Self::rgba(
            channel(self.r, foreground.r),
            channel(self.g, foreground.g),
            channel(self.b, foreground.b),
            ((sum + 127) / 255) as u8,
        )
    }
}

/// A string did not contain three or four one- or two-digit hex channels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParseColorError;
impl std::fmt::Display for ParseColorError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("expected #RGB, #RGBA, #RRGGBB or #RRGGBBAA")
    }
}
impl std::error::Error for ParseColorError {}

impl std::str::FromStr for Color {
    type Err = ParseColorError;
    /// Hexadecimal sRGB with optional trailing alpha and optional leading #.
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let digits = value.strip_prefix('#').unwrap_or(value);
        if !matches!(digits.len(), 3 | 4 | 6 | 8) || !digits.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(ParseColorError);
        }
        let value = u32::from_str_radix(digits, 16).map_err(|_| ParseColorError)?;
        Ok(match digits.len() {
            6 => Self::hex(value),
            8 => Self::hex_alpha(value),
            n => {
                let rgba = if n == 3 { value << 4 | 15 } else { value };
                let channel = |shift: u32| ((rgba >> shift) & 15) as u8 * 17;
                Self::rgba(channel(12), channel(8), channel(4), channel(0))
            }
        })
    }
}
impl TryFrom<&str> for Color {
    type Error = ParseColorError;
    fn try_from(value: &str) -> Result<Self, Self::Error> {
        value.parse()
    }
}

fn byte(fraction: f32) -> u8 {
    (255. * fraction.clamp(0., 1.)).round() as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_hue_changes_preserve_translucent_colors() {
        let base = Color::try_from("#460a4680").unwrap();
        assert_eq!(base, Color::hex_alpha(0x460a4680));
        assert_eq!("#abc8".parse(), Ok(Color::hex_alpha(0xaabbcc88)));
        assert_eq!("+abc".parse::<Color>(), Err(ParseColorError));
        let overlay = Color::rgb(40, 100, 220).alpha(0.5);
        assert_eq!(base.blend(overlay), Color::rgba(50, 70, 170, 192));
        let (h, s, l) = base.hsl();
        assert_eq!(Color::hsla(h - 1., s, l, 0.5), base);
        assert_eq!(
            Color::hsla(h + 0.5, s, l, 0.5),
            Color::rgba(10, 70, 10, 128)
        );
    }
}
