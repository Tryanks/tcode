use super::Color;

impl Color {
    pub const RED: Self = Self::rgb(255, 0, 0);
    pub const GREEN: Self = Self::rgb(0, 255, 0);

    pub const fn hex_alpha(v: u32) -> Self {
        Self::rgba((v >> 24) as u8, (v >> 16) as u8, (v >> 8) as u8, v as u8)
    }

    pub fn alpha(self, alpha: f32) -> Self {
        Self {
            a: channel(alpha),
            ..self
        }
    }

    pub fn opacity(self, factor: f32) -> Self {
        self.alpha(self.a as f32 / 255. * factor.clamp(0., 1.))
    }

    pub fn blend(self, foreground: Color) -> Self {
        let top = foreground.a as f32 / 255.;
        let bottom = self.a as f32 / 255. * (1. - top);
        let alpha = top + bottom;
        if alpha == 0. {
            return Color::TRANSPARENT;
        }
        let mix = |a: u8, b: u8| ((a as f32 * bottom + b as f32 * top) / alpha).round() as u8;
        Self::rgba(
            mix(self.r, foreground.r),
            mix(self.g, foreground.g),
            mix(self.b, foreground.b),
            channel(alpha),
        )
    }

    pub fn hsla(hue: f32, saturation: f32, lightness: f32, alpha: f32) -> Self {
        let l = lightness.clamp(0., 1.);
        let scale = saturation.clamp(0., 1.) * l.min(1. - l);
        let component = |p: f32| {
            let k = (hue * 12. + p).rem_euclid(12.);
            channel(l - scale * (k - 3.).min(9. - k).clamp(-1., 1.))
        };
        Self::rgba(component(0.), component(8.), component(4.), channel(alpha))
    }

    pub fn hsl(self) -> (f32, f32, f32) {
        let [r, g, b] = [self.r, self.g, self.b].map(|v| v as f32 / 255.);
        let high = r.max(g).max(b);
        let low = r.min(g).min(b);
        let delta = high - low;
        let l = (high + low) / 2.;
        if delta == 0. {
            return (0., 0., l);
        }
        let h = if high == r {
            (g - b) / delta
        } else if high == g {
            (b - r) / delta + 2.
        } else {
            (r - g) / delta + 4.
        };
        (
            (h / 6.).rem_euclid(1.),
            delta / (1. - (2. * l - 1.).abs()),
            l,
        )
    }
}

fn channel(value: f32) -> u8 {
    (value.clamp(0., 1.) * 255.).round() as u8
}

impl TryFrom<&str> for Color {
    type Error = &'static str;
    fn try_from(input: &str) -> Result<Self, Self::Error> {
        let digits = input.strip_prefix('#').unwrap_or(input);
        if !digits.as_bytes().iter().all(u8::is_ascii_hexdigit) {
            return Err("invalid hex color");
        }
        let raw = u32::from_str_radix(digits, 16).map_err(|_| "invalid hex color")?;
        match digits.len() {
            6 => Ok(Self::hex(raw)),
            8 => Ok(Self::hex_alpha(raw)),
            3 | 4 => {
                let rgba = if digits.len() == 3 {
                    raw << 4 | 15
                } else {
                    raw
                };
                let byte = |n: u32| (((rgba >> n) & 15) * 17) as u8;
                Ok(Self::rgba(byte(12), byte(8), byte(4), byte(0)))
            }
            _ => Err("invalid hex color length"),
        }
    }
}
