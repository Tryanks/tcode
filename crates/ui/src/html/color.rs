use gpui::{Hsla, Rgba};

use super::css::{MAX_NESTING, number};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum CssColor {
    Exact(Hsla),
    CurrentColor,
}

impl CssColor {
    pub(crate) fn resolve(self, current: Hsla) -> Hsla {
        match self {
            Self::Exact(color) => color,
            Self::CurrentColor => current,
        }
    }
}

pub(crate) fn hsla_to_css(color: Hsla) -> String {
    let rgba: Rgba = color.into();
    let r = (rgba.r.clamp(0.0, 1.0) * 255.0).round() as u8;
    let g = (rgba.g.clamp(0.0, 1.0) * 255.0).round() as u8;
    let b = (rgba.b.clamp(0.0, 1.0) * 255.0).round() as u8;
    let a = rgba.a.clamp(0.0, 1.0);
    if (a - 1.0).abs() < 0.002 {
        format!("#{r:02x}{g:02x}{b:02x}")
    } else {
        format!("rgba({r},{g},{b},{a:.3})")
    }
}

pub(crate) fn parse_color_for_mode(raw: &str, dark: bool) -> Option<CssColor> {
    parse_nested_color(raw, dark, 0)
}

fn parse_nested_color(raw: &str, dark: bool, depth: usize) -> Option<CssColor> {
    if depth > MAX_NESTING {
        return None;
    }
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if s.eq_ignore_ascii_case("currentcolor") {
        return Some(CssColor::CurrentColor);
    }
    if s.eq_ignore_ascii_case("transparent") {
        return Some(CssColor::Exact(Hsla::transparent_black()));
    }
    if let Some(hex) = s.strip_prefix('#') {
        return parse_hex(hex).map(CssColor::Exact);
    }
    let lower = s.to_ascii_lowercase();
    if let Some(inner) = strip_func(&lower, "light-dark") {
        let parts = split_top_level_commas(inner);
        if parts.len() == 2 {
            let chosen = if dark { parts[1] } else { parts[0] };
            return parse_nested_color(chosen, dark, depth + 1);
        }
        return None;
    }
    if let Some(inner) = strip_func(&lower, "rgba").or_else(|| strip_func(&lower, "rgb")) {
        return parse_rgb(inner).map(CssColor::Exact);
    }
    if let Some(inner) = strip_func(&lower, "hsla").or_else(|| strip_func(&lower, "hsl")) {
        return parse_hsl(inner).map(CssColor::Exact);
    }
    if let Some(inner) = strip_func(&lower, "color-mix") {
        return parse_color_mix(inner, dark, depth);
    }
    named_color(&lower).map(|rgb| CssColor::Exact(rgb_u32(rgb, 1.0)))
}

fn strip_func<'a>(s: &'a str, name: &str) -> Option<&'a str> {
    let rest = s.strip_prefix(name)?.trim_start();
    let inner = rest.strip_prefix('(')?.strip_suffix(')')?;
    Some(inner.trim())
}

fn rgb_u32(hex: u32, alpha: f32) -> Hsla {
    let r = ((hex >> 16) & 0xff) as f32 / 255.0;
    let g = ((hex >> 8) & 0xff) as f32 / 255.0;
    let b = (hex & 0xff) as f32 / 255.0;
    Rgba { r, g, b, a: alpha }.into()
}

fn parse_hex(hex: &str) -> Option<Hsla> {
    let bytes = hex.as_bytes();
    let hex_val = |b: u8| -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    };
    let pair = |hi: u8, lo: u8| -> Option<f32> {
        Some(((hex_val(hi)? << 4) | hex_val(lo)?) as f32 / 255.0)
    };
    let dup = |c: u8| -> Option<f32> {
        let v = hex_val(c)?;
        Some(((v << 4) | v) as f32 / 255.0)
    };
    let (r, g, b, a) = match bytes.len() {
        3 => (dup(bytes[0])?, dup(bytes[1])?, dup(bytes[2])?, 1.0),
        4 => (
            dup(bytes[0])?,
            dup(bytes[1])?,
            dup(bytes[2])?,
            dup(bytes[3])?,
        ),
        6 => (
            pair(bytes[0], bytes[1])?,
            pair(bytes[2], bytes[3])?,
            pair(bytes[4], bytes[5])?,
            1.0,
        ),
        8 => (
            pair(bytes[0], bytes[1])?,
            pair(bytes[2], bytes[3])?,
            pair(bytes[4], bytes[5])?,
            pair(bytes[6], bytes[7])?,
        ),
        _ => return None,
    };
    Some(Rgba { r, g, b, a }.into())
}

fn parse_rgb(inner: &str) -> Option<Hsla> {
    let (channels, alpha) = split_channels_and_alpha(inner);
    if channels.len() < 3 {
        return None;
    }
    let parse_channel = |token: &str| -> Option<f32> {
        let t = token.trim();
        if let Some(pct) = t.strip_suffix('%') {
            Some((number(pct)? / 100.0).clamp(0.0, 1.0))
        } else {
            Some((number(t)? / 255.0).clamp(0.0, 1.0))
        }
    };
    let r = parse_channel(channels[0])?;
    let g = parse_channel(channels[1])?;
    let b = parse_channel(channels[2])?;
    let a = match alpha.or_else(|| channels.get(3).copied()) {
        Some(tok) => parse_alpha(tok)?,
        None => 1.0,
    };
    Some(Rgba { r, g, b, a }.into())
}

fn parse_hsl(inner: &str) -> Option<Hsla> {
    let (channels, alpha) = split_channels_and_alpha(inner);
    if channels.len() < 3 {
        return None;
    }
    let h = parse_angle_deg(channels[0])?.rem_euclid(360.0) / 360.0;
    if !h.is_finite() {
        return None;
    }
    let s = parse_percent_unit(channels[1])?;
    let l = parse_percent_unit(channels[2])?;
    let a = match alpha.or_else(|| channels.get(3).copied()) {
        Some(tok) => parse_alpha(tok)?,
        None => 1.0,
    };
    Some(Hsla { h, s, l, a })
}

fn split_channels_and_alpha(inner: &str) -> (Vec<&str>, Option<&str>) {
    if let Some((left, right)) = inner.split_once('/') {
        let chans = left
            .split(|c: char| c.is_ascii_whitespace() || c == ',')
            .filter(|t| !t.is_empty())
            .collect();
        (chans, Some(right.trim()))
    } else if inner.contains(',') {
        let chans = inner
            .split(',')
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .collect();
        (chans, None)
    } else {
        let chans = inner.split_whitespace().collect();
        (chans, None)
    }
}

fn parse_angle_deg(raw: &str) -> Option<f32> {
    let t = raw.trim();
    if let Some(v) = t.strip_suffix("deg") {
        number(v)
    } else if let Some(v) = t.strip_suffix("turn") {
        number(v).map(|x| x * 360.0)
    } else if let Some(v) = t.strip_suffix("grad") {
        number(v).map(|x| x * 0.9)
    } else if let Some(v) = t.strip_suffix("rad") {
        number(v).map(f32::to_degrees)
    } else {
        number(t)
    }
}

fn parse_percent_unit(raw: &str) -> Option<f32> {
    let t = raw.trim();
    if let Some(v) = t.strip_suffix('%') {
        Some((number(v)? / 100.0).clamp(0.0, 1.0))
    } else {
        Some((number(t)? / 100.0).clamp(0.0, 1.0))
    }
}

fn parse_alpha(raw: &str) -> Option<f32> {
    let t = raw.trim();
    if let Some(v) = t.strip_suffix('%') {
        Some((number(v)? / 100.0).clamp(0.0, 1.0))
    } else {
        Some(number(t)?.clamp(0.0, 1.0))
    }
}

fn parse_color_mix(inner: &str, dark: bool, depth: usize) -> Option<CssColor> {
    let parts = split_top_level_commas(inner);
    if parts.len() != 3 {
        return None;
    }
    let (c1, p1) = parse_mix_arg(parts[1], dark, depth)?;
    let (c2, p2) = parse_mix_arg(parts[2], dark, depth)?;
    let (w1, w2) = match (p1, p2) {
        (Some(a), Some(b)) => {
            let sum = a + b;
            if sum <= 0.0 {
                return None;
            }
            (a / sum, b / sum)
        }
        (Some(a), None) => (a.clamp(0.0, 1.0), (1.0 - a).clamp(0.0, 1.0)),
        (None, Some(b)) => ((1.0 - b).clamp(0.0, 1.0), b.clamp(0.0, 1.0)),
        (None, None) => (0.5, 0.5),
    };
    let r1: Rgba = c1.into();
    let r2: Rgba = c2.into();
    let a = r1.a * w1 + r2.a * w2;
    let mixed = if a <= 1e-6 {
        Rgba {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.0,
        }
    } else {
        Rgba {
            r: ((r1.r * r1.a * w1 + r2.r * r2.a * w2) / a).clamp(0.0, 1.0),
            g: ((r1.g * r1.a * w1 + r2.g * r2.a * w2) / a).clamp(0.0, 1.0),
            b: ((r1.b * r1.a * w1 + r2.b * r2.a * w2) / a).clamp(0.0, 1.0),
            a: a.clamp(0.0, 1.0),
        }
    };
    Some(CssColor::Exact(mixed.into()))
}

fn parse_mix_arg(arg: &str, dark: bool, depth: usize) -> Option<(Hsla, Option<f32>)> {
    let trimmed = arg.trim();
    let mut color_str = trimmed;
    let mut pct = None;
    if let Some(last_space) = find_top_level_last_space(trimmed) {
        let head = trimmed[..last_space].trim();
        let tail = trimmed[last_space + 1..].trim();
        if let Some(p) = tail.strip_suffix('%').and_then(number) {
            color_str = head;
            pct = Some(p / 100.0);
        } else if let Some(p) = head.strip_suffix('%').and_then(number) {
            color_str = tail;
            pct = Some(p / 100.0);
        }
    }
    match parse_nested_color(color_str, dark, depth + 1)? {
        CssColor::Exact(c) => Some((c, pct)),
        CssColor::CurrentColor => None,
    }
}

pub(crate) fn split_top_level_commas(input: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0u32;
    let mut start = 0;
    for (i, ch) in input.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                out.push(input[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    let tail = input[start..].trim();
    if !tail.is_empty() {
        out.push(tail);
    }
    out
}

fn find_top_level_last_space(input: &str) -> Option<usize> {
    let mut depth = 0u32;
    let mut last = None;
    for (i, ch) in input.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            c if c.is_ascii_whitespace() && depth == 0 => last = Some(i),
            _ => {}
        }
    }
    last
}

fn named_color(name: &str) -> Option<u32> {
    const COLORS: &str = concat!(
        "black:000000 white:ffffff red:ff0000 green:008000 blue:0000ff yellow:ffff00 cyan:00ffff ",
        "aqua:00ffff magenta:ff00ff fuchsia:ff00ff gray:808080 grey:808080 darkgray:a9a9a9 ",
        "darkgrey:a9a9a9 lightgray:d3d3d3 lightgrey:d3d3d3 dimgray:696969 dimgrey:696969 ",
        "silver:c0c0c0 gainsboro:dcdcdc whitesmoke:f5f5f5 snow:fffafa ivory:fffff0 ",
        "ghostwhite:f8f8ff aliceblue:f0f8ff azure:f0ffff mintcream:f5fffa honeydew:f0fff0 ",
        "linen:faf0e6 beige:f5f5dc cornsilk:fff8dc floralwhite:fffaf0 seashell:fff5ee ",
        "oldlace:fdf5e6 lavenderblush:fff0f5 mistyrose:ffe4e1 antiquewhite:faebd7 ",
        "blanchedalmond:ffebcd bisque:ffe4c4 wheat:f5deb3 navajowhite:ffdead peachpuff:ffdab9 ",
        "papayawhip:ffefd5 moccasin:ffe4b5 lemonchiffon:fffacd lightyellow:ffffe0 ",
        "lightgoldenrodyellow:fafad2 khaki:f0e68c darkkhaki:bdb76b palegoldenrod:eee8aa ",
        "gold:ffd700 orange:ffa500 darkorange:ff8c00 coral:ff7f50 tomato:ff6347 orangered:ff4500 ",
        "salmon:fa8072 lightsalmon:ffa07a darksalmon:e9967a lightcoral:f08080 indianred:cd5c5c ",
        "crimson:dc143c firebrick:b22222 darkred:8b0000 maroon:800000 brown:a52a2a sienna:a0522d ",
        "saddlebrown:8b4513 chocolate:d2691e peru:cd853f sandybrown:f4a460 burlywood:deb887 ",
        "tan:d2b48c rosybrown:bc8f8f goldenrod:daa520 darkgoldenrod:b8860b pink:ffc0cb ",
        "lightpink:ffb6c1 hotpink:ff69b4 deeppink:ff1493 palevioletred:db7093 ",
        "mediumvioletred:c71585 lavender:e6e6fa thistle:d8bfd8 plum:dda0dd violet:ee82ee ",
        "orchid:da70d6 mediumorchid:ba55d3 darkorchid:9932cc darkviolet:9400d3 blueviolet:8a2be2 ",
        "mediumpurple:9370db rebeccapurple:663399 purple:800080 darkmagenta:8b008b indigo:4b0082 ",
        "slateblue:6a5acd darkslateblue:483d8b mediumslateblue:7b68ee lime:00ff00 limegreen:32cd32 ",
        "chartreuse:7fff00 lawngreen:7cfc00 greenyellow:adff2f yellowgreen:9acd32 ",
        "springgreen:00ff7f mediumspringgreen:00fa9a lightgreen:90ee90 palegreen:98fb98 ",
        "darkseagreen:8fbc8f mediumseagreen:3cb371 seagreen:2e8b57 forestgreen:228b22 ",
        "darkgreen:006400 olive:808000 olivedrab:6b8e23 darkolivegreen:556b2f aquamarine:7fffd4 ",
        "mediumaquamarine:66cdaa paleturquoise:afeeee turquoise:40e0d0 mediumturquoise:48d1cc ",
        "darkturquoise:00ced1 lightseagreen:20b2aa cadetblue:5f9ea0 darkcyan:008b8b teal:008080 ",
        "lightcyan:e0ffff powderblue:b0e0e6 lightblue:add8e6 lightskyblue:87cefa skyblue:87ceeb ",
        "deepskyblue:00bfff dodgerblue:1e90ff cornflowerblue:6495ed steelblue:4682b4 ",
        "lightsteelblue:b0c4de royalblue:4169e1 mediumblue:0000cd darkblue:00008b navy:000080 ",
        "midnightblue:191970 slategray:708090 slategrey:708090 lightslategray:778899 ",
        "lightslategrey:778899 darkslategray:2f4f4f darkslategrey:2f4f4f",
    );
    COLORS.split(' ').find_map(|entry| {
        let (key, hex) = entry.split_once(':')?;
        (key == name)
            .then(|| u32::from_str_radix(hex, 16).ok())
            .flatten()
    })
}
