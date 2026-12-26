use crate::ui_prelude::*;
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use base64::Engine as _;
use gpui::{Hsla, RenderImage, Size, SvgRenderer, Task, size};

use super::HtmlState;
use super::color::{hsla_to_css, parse_color_for_mode};
use super::css::{Vars, number, resolve_vars_in_text};
use super::raster::{self, Picture, Recent};

const MAX_SVG_BYTES: usize = 4 * 1024 * 1024;

const UNSIZED: Size<f32> = Size {
    width: 480.0,
    height: 240.0,
};

#[derive(Clone)]
pub(crate) enum RasterState {
    Ready(Picture),
    Failed(SharedString),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct RasterKey {
    pub(crate) content: u64,
    scale: u32,
}

impl RasterKey {
    pub(crate) fn svg(content: u64, natural: Size<f32>, shown: f32) -> (Self, f32) {
        let step = if shown.is_finite() && shown > 0.0 {
            2f32.powf(shown.log2().ceil())
        } else {
            1.0
        };
        let scale = raster::scale(natural, step);
        let key = Self {
            content,
            scale: scale.to_bits(),
        };
        (key, scale)
    }

    pub(crate) fn image(content: u64) -> Self {
        Self { content, scale: 0 }
    }
}

thread_local! {
    static RECENT: RefCell<Recent<RasterKey, RasterState>> =
        RefCell::new(Recent::new(|state| match state {
            RasterState::Ready(picture) => picture.bytes(),
            RasterState::Failed(_) => 0,
        }));
}

type Drawn = Result<(Arc<RenderImage>, Size<Pixels>), SharedString>;

#[derive(Default)]
pub(crate) struct MediaSlots {
    resolved: HashMap<RasterKey, RasterState>,
    in_flight: HashMap<RasterKey, Task<()>>,
}

impl MediaSlots {
    pub(crate) fn clear(&mut self) {
        self.resolved.clear();
        self.in_flight.clear();
    }

    pub(crate) fn len(&self) -> usize {
        self.resolved.len() + self.in_flight.len()
    }

    pub(crate) fn holds(&self, key: RasterKey) -> bool {
        self.resolved.contains_key(&key)
    }

    pub(crate) fn find(&self, key: RasterKey) -> Option<(RasterKey, RasterState)> {
        if let Some(state) = self.resolved.get(&key) {
            return Some((key, state.clone()));
        }
        if let Some(state) = RECENT.with(|recent| recent.borrow_mut().get(&key)) {
            return Some((key, state));
        }
        self.resolved
            .iter()
            .find(|(held, state)| {
                held.content == key.content && matches!(state, RasterState::Ready(_))
            })
            .map(|(held, state)| (*held, state.clone()))
    }

    pub(crate) fn retain(&mut self, used: &HashSet<RasterKey>) {
        self.resolved.retain(|key, _| used.contains(key));
        self.in_flight.retain(|key, _| used.contains(key));
    }

    pub(crate) fn ensure(
        &mut self,
        key: RasterKey,
        draw: impl FnOnce(&SvgRenderer) -> Drawn + Send + 'static,
        cx: &mut Context<HtmlState>,
    ) {
        if self.resolved.contains_key(&key) || self.in_flight.contains_key(&key) {
            return;
        }
        if let Some(recent) = RECENT.with(|recent| recent.borrow_mut().get(&key)) {
            self.resolved.insert(key, recent);
            return;
        }
        let renderer = cx.svg_renderer();
        let drawing = cx
            .background_executor()
            .spawn(async move { draw(&renderer) });
        let task = cx.spawn(async move |this, cx| {
            let drawn = drawing.await;
            let _ = this.update(cx, |state, cx| {
                let outcome = match drawn {
                    Ok((image, size)) => RasterState::Ready(Picture::new(image, size, cx)),
                    Err(error) => RasterState::Failed(error),
                };
                RECENT.with(|recent| recent.borrow_mut().insert(key, outcome.clone()));
                state.media.in_flight.remove(&key);
                state.media.resolved.insert(key, outcome);
                cx.notify();
            });
        });
        self.in_flight.insert(key, task);
    }
}

fn failed(error: impl std::fmt::Display) -> SharedString {
    tr_s!("html.picture_failed", error = error).into()
}

pub(crate) fn draw_svg(xml: &str, scale: f32, renderer: &SvgRenderer) -> Drawn {
    raster::rasterize(xml.as_bytes(), scale, renderer).map_err(failed)
}

pub(crate) struct PreparedSvg {
    pub(crate) xml: String,
    pub(crate) natural: Size<f32>,
}

impl PreparedSvg {
    pub(crate) fn content(&self) -> u64 {
        crate::hash_key(&("svg", &self.xml))
    }
}

pub(crate) struct SvgPage<'a> {
    pub(crate) color: Hsla,
    pub(crate) vars: &'a Vars,
    pub(crate) dark: bool,
    pub(crate) font_sans: &'a str,
    pub(crate) font_mono: &'a str,
}

impl SvgPage<'_> {
    fn sans(&self) -> String {
        (!self.font_sans.is_empty())
            .then_some(self.font_sans)
            .into_iter()
            .chain(crate::i18n::cjk_fallback_families().iter().copied())
            .map(|family| format!("'{family}', "))
            .collect::<String>()
            + "sans-serif"
    }

    fn resolve(&self, text: &str, limit: usize) -> Option<String> {
        let mono = format!("'{}', monospace", self.font_mono);
        let text = replace_ascii_case_insensitive(text, "var(--font-sans)", &self.sans());
        let text = replace_ascii_case_insensitive(&text, "var(--font-mono)", &mono);
        let text = resolve_vars_in_text(&text, self.vars, limit)?;
        Some(self.with_plain_colors(&text))
    }

    fn with_plain_colors(&self, text: &str) -> String {
        let bytes = text.as_bytes();
        let mut out = String::with_capacity(text.len());
        let mut copied = 0;
        let mut at = 0;
        while at < bytes.len() {
            let function = [&b"color-mix("[..], b"light-dark("]
                .into_iter()
                .filter_map(|name| {
                    find_ascii_case_insensitive(&bytes[at..], name).map(|found| at + found)
                })
                .min();
            let Some(start) = function else {
                break;
            };
            let mut depth = 0usize;
            let end = bytes[start..].iter().position(|&b| {
                match b {
                    b'(' => depth += 1,
                    b')' => depth -= 1,
                    _ => {}
                }
                b == b')' && depth == 0
            });
            let Some(end) = end.map(|end| start + end + 1) else {
                break;
            };
            at = end;
            if let Some(color) = parse_color_for_mode(&text[start..end], self.dark, self.color) {
                out.push_str(&text[copied..start]);
                out.push_str(&hsla_to_css(color));
                copied = end;
            }
        }
        out.push_str(&text[copied..]);
        out
    }
}

pub(crate) fn page_css(sheet: &str, page: &SvgPage<'_>) -> String {
    page.resolve(sheet, MAX_SVG_BYTES)
        .filter(|resolved| !resolved.contains("]]>") && resolved.len() < MAX_SVG_BYTES)
        .unwrap_or_default()
}

pub(crate) fn draws_nothing(raw_svg: &str) -> bool {
    let open = open_tag_end(raw_svg).map_or(raw_svg, |gt| &raw_svg[..gt]);
    let zero = |name: &str| {
        read_svg_attr(open, name).is_some_and(|value| {
            let value = value.trim();
            number(value.strip_suffix("px").unwrap_or(value)) == Some(0.0)
        })
    };
    zero("width") || zero("height")
}

fn tags(xml: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut at = 0;
    std::iter::from_fn(move || {
        loop {
            let start = at + xml[at..].find('<')?;
            let rest = &xml[start..];
            if rest.starts_with("<!--") {
                at = start + rest.find("-->")? + 3;
                continue;
            }
            if rest.starts_with("<![CDATA[") {
                at = start + rest.find("]]>")? + 3;
                continue;
            }
            let gt = open_tag_end(rest)?;
            at = start + gt + 1;
            if !rest.starts_with("<!") && !rest.starts_with("<?") {
                return Some((start, &rest[..gt]));
            }
        }
    })
}

pub(crate) fn named_elements(raw_svg: &str) -> Vec<(&str, Range<usize>)> {
    let mut named = Vec::new();
    let mut open = Vec::new();
    for (start, tag) in tags(raw_svg) {
        let end = start + tag.len() + 1;
        if tag.starts_with("</") {
            if let Some(Some(index)) = open.pop() {
                let (_, element): &mut (&str, Range<usize>) = &mut named[index];
                element.end = end;
            }
            continue;
        }
        let closed = tag.ends_with('/');
        let index = read_svg_attr(tag, "id").map(|id| {
            named.push((id, start..if closed { end } else { start }));
            named.len() - 1
        });
        if !closed {
            open.push(index);
        }
    }
    named.retain(|(_, element)| !element.is_empty());
    named
}

fn references(text: &str) -> impl Iterator<Item = &str> {
    text.match_indices('#').filter_map(|(at, _)| {
        let before = text[..at]
            .trim_end_matches(|c: char| c.is_ascii_whitespace() || matches!(c, '"' | '\''));
        let follows = |before: &str, name: &str| {
            before
                .len()
                .checked_sub(name.len())
                .and_then(|start| before.get(start..))
                .is_some_and(|end| end.eq_ignore_ascii_case(name))
        };
        let refers = follows(before, "url(")
            || before
                .strip_suffix('=')
                .is_some_and(|before| follows(before.trim_end(), "href"));
        let id = &text[at + 1..];
        let end = id.find(['"', '\'', ')']).filter(|_| refers)?;
        Some(id[..end].trim_end())
    })
}

pub(crate) fn with_referenced<'a, 'p>(
    raw_svg: Cow<'a, str>,
    styles: [&str; 2],
    element: impl Fn(&str) -> Option<&'p str>,
) -> Cow<'a, str> {
    let mut wanted = String::new();
    {
        let ids = |svg| named_elements(svg).into_iter().map(|(id, _)| id);
        let mut held: HashSet<&str> = ids(&raw_svg).collect();
        let mut unread = vec![&*raw_svg, styles[0], styles[1]];
        while let Some(text) = unread.pop() {
            for id in references(text) {
                if !held.contains(id)
                    && let Some(element) = element(id)
                {
                    held.extend(ids(element));
                    wanted.push_str(element);
                    unread.push(element);
                }
            }
        }
    }
    match open_tag_end(&raw_svg) {
        Some(gt) if !wanted.is_empty() && raw_svg.as_bytes()[gt - 1] != b'/' => {
            Cow::Owned(format!(
                r#"{}<defs xmlns:xlink="http://www.w3.org/1999/xlink">{wanted}</defs>{}"#,
                &raw_svg[..=gt],
                &raw_svg[gt + 1..]
            ))
        }
        _ => raw_svg,
    }
}

pub(crate) fn with_css_size<'a>(
    raw_svg: &'a str,
    width: Option<f32>,
    height: Option<f32>,
) -> Cow<'a, str> {
    let (Some(width), Some(height)) = (width, height) else {
        return Cow::Borrowed(raw_svg);
    };
    let Some(gt) = open_tag_end(raw_svg) else {
        return Cow::Borrowed(raw_svg);
    };
    let open = &raw_svg[..gt];
    let named = ["width", "height", "viewBox"]
        .iter()
        .any(|name| read_svg_attr(open, name).is_some());
    if named || width < 1.0 || height < 1.0 {
        return Cow::Borrowed(raw_svg);
    }
    let at = if open.ends_with('/') { gt - 1 } else { gt };
    Cow::Owned(format!(
        r#"{} width="{width}" height="{height}"{}"#,
        &raw_svg[..at],
        &raw_svg[at..]
    ))
}

fn with_text_fill(xml: &str, color: &str) -> String {
    let mut out = String::with_capacity(xml.len() + 64);
    let mut copied = 0;
    let mut filled: Vec<bool> = Vec::new();
    for (start, tag) in tags(xml) {
        if tag.starts_with("</") {
            filled.pop();
            continue;
        }
        let name_end = tag[1..]
            .find(|c: char| c.is_ascii_whitespace() || c == '/')
            .map_or(tag.len(), |end| end + 1);
        let has_fill = read_svg_attr(tag, "fill").is_some()
            || read_svg_attr(tag, "style").is_some_and(|style| style.contains("fill"));
        let inside = filled.last().copied().unwrap_or(false);
        if tag[1..name_end].eq_ignore_ascii_case("text") && !has_fill && !inside {
            out.push_str(&xml[copied..start + name_end]);
            out.push_str(&format!(r#" fill="{color}""#));
            copied = start + name_end;
        }
        if !tag.ends_with('/') {
            filled.push(inside || has_fill);
        }
    }
    out.push_str(&xml[copied..]);
    out
}

pub(crate) fn prepare_svg(
    raw_svg: &str,
    page: &SvgPage<'_>,
    css: &str,
    paint: Option<&str>,
) -> Option<PreparedSvg> {
    let xml = page.resolve(raw_svg, MAX_SVG_BYTES)?;
    let cur_css = hsla_to_css(page.color);
    let xml = without_external_references(&xml);
    let mut xml = with_text_fill(&xml, &cur_css);

    let natural = extract_svg_dimensions(&xml);

    if let Some(gt) = open_tag_end(&xml) {
        let open_tag = &xml[..gt];
        let mut additions = String::new();
        if !open_tag.to_ascii_lowercase().contains("xmlns=") {
            additions.push_str(r#" xmlns="http://www.w3.org/2000/svg""#);
        }
        if !open_tag.to_ascii_lowercase().contains("color=") {
            additions.push_str(&format!(r#" color="{cur_css}""#));
        }
        if read_svg_attr(open_tag, "font-family").is_none() {
            additions.push_str(&format!(r#" font-family="{}""#, page.sans()));
        }
        let own_style = read_svg_attr(open_tag, "style").map(str::to_owned);
        if let Some(paint) = paint
            && own_style.is_none()
        {
            additions.push_str(&format!(r#" style="{paint}""#));
        }
        let width_is_pct =
            read_svg_attr(open_tag, "width").is_some_and(|w| w.trim().ends_with('%'));
        let height_is_pct =
            read_svg_attr(open_tag, "height").is_some_and(|h| h.trim().ends_with('%'));
        if read_svg_attr(open_tag, "width").is_none() {
            additions.push_str(&format!(r#" width="{}""#, natural.width.round() as u32));
        }
        if read_svg_attr(open_tag, "height").is_none() {
            additions.push_str(&format!(r#" height="{}""#, natural.height.round() as u32));
        }
        if !additions.is_empty() {
            let insert_at = if xml.as_bytes().get(gt.saturating_sub(1)) == Some(&b'/') {
                gt - 1
            } else {
                gt
            };
            xml.insert_str(insert_at, &additions);
        }
        if width_is_pct {
            xml = replace_pct_svg_attr(&xml, "width", natural.width.round() as u32);
        }
        if height_is_pct {
            xml = replace_pct_svg_attr(&xml, "height", natural.height.round() as u32);
        }
    }

    if let Some(gt) = open_tag_end(&xml)
        && xml.as_bytes().get(gt.saturating_sub(1)) != Some(&b'/')
    {
        xml.insert_str(gt + 1, &format!("<style><![CDATA[{css}]]></style>"));
    }

    (xml.len() <= MAX_SVG_BYTES).then_some(PreparedSvg { xml, natural })
}

pub(crate) fn data_image_content(src: &str) -> u64 {
    crate::hash_key(&("data-img", src))
}

pub(crate) fn draw_data_image(data_uri: &str, renderer: &SvgRenderer) -> Drawn {
    let (meta, payload) = data_uri
        .strip_prefix("data:")
        .and_then(|rest| rest.split_once(','))
        .ok_or_else(|| tr_s!("html.data_uri_malformed"))?;
    let meta_lower = meta.to_ascii_lowercase();
    let bytes = if meta_lower.contains(";base64") {
        base64::engine::general_purpose::STANDARD
            .decode(payload.trim().as_bytes())
            .map_err(failed)?
    } else {
        percent_encoding::percent_decode_str(payload).collect()
    };

    if meta_lower.starts_with("image/svg+xml") {
        let svg = String::from_utf8(bytes).map_err(failed)?;
        let svg = without_external_references(&svg);
        let natural = extract_svg_dimensions(&svg);
        return draw_svg(&svg, raster::scale(natural, 1.0), renderer);
    }

    let reader = || {
        image::ImageReader::new(std::io::Cursor::new(&bytes))
            .with_guessed_format()
            .map_err(failed)
    };
    let (w, h) = reader()?.into_dimensions().map_err(failed)?;
    if w as f32 * h as f32 > raster::MAX_PIXELS {
        return Err(tr_s!("html.image_too_large", width = w, height = h).into());
    }
    let mut bgra = reader()?.decode().map_err(failed)?.into_rgba8();
    for pixel in bgra.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let frame = image::Frame::new(bgra);
    let render_image = Arc::new(RenderImage::new(vec![frame]));
    Ok((render_image, size(px(w as f32), px(h as f32))))
}

fn without_external_references(svg: &str) -> String {
    let svg = without_doctype(svg);
    let bytes = svg.as_bytes();
    let is_space = |b: u8| matches!(b, b' ' | b'\t' | b'\r' | b'\n');
    let is_name =
        |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':' | b'.') || b >= 0x80;
    let mut out = String::with_capacity(svg.len());
    let mut copied = 0;
    let mut at = 0;
    while let Some(found) = find_ascii_case_insensitive(&bytes[at..], b"href") {
        let name_end = at + found + 4;
        at = name_end;
        let mut i = name_end;
        while bytes.get(i).copied().is_some_and(is_space) {
            i += 1;
        }
        if bytes.get(i) != Some(&b'=') {
            continue;
        }
        i += 1;
        while bytes.get(i).copied().is_some_and(is_space) {
            i += 1;
        }
        let Some(&quote) = bytes.get(i).filter(|b| matches!(b, b'"' | b'\'')) else {
            continue;
        };
        let value_start = i + 1;
        let Some(len) = bytes[value_start..].iter().position(|&b| b == quote) else {
            break;
        };
        let value = svg[value_start..value_start + len].trim_start();
        at = value_start + len + 1;
        let internal = value.starts_with('#')
            || value
                .get(..5)
                .is_some_and(|scheme| scheme.eq_ignore_ascii_case("data:"));
        if internal {
            continue;
        }
        let mut name_start = name_end - 4;
        while name_start > copied && is_name(bytes[name_start - 1]) {
            name_start -= 1;
        }
        out.push_str(&svg[copied..name_start]);
        copied = at;
    }
    out.push_str(&svg[copied..]);
    out
}

fn without_doctype(svg: &str) -> Cow<'_, str> {
    let mut svg = Cow::Borrowed(svg);
    while let Some(start) = find_ascii_case_insensitive(svg.as_bytes(), b"<!doctype") {
        let bytes = svg.as_bytes();
        let mut end = start + 9;
        let mut quote = 0u8;
        let mut subsets = 0usize;
        while end < bytes.len() {
            let b = bytes[end];
            end += 1;
            if quote != 0 {
                if b == quote {
                    quote = 0;
                }
                continue;
            }
            match b {
                b'"' | b'\'' => quote = b,
                b'[' => subsets += 1,
                b']' => subsets = subsets.saturating_sub(1),
                b'>' if subsets == 0 => break,
                _ => {}
            }
        }
        svg = Cow::Owned(format!("{}{}", &svg[..start], &svg[end..]));
    }
    svg
}

fn find_ascii_case_insensitive(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window.eq_ignore_ascii_case(needle))
}

fn open_tag_end(svg: &str) -> Option<usize> {
    let mut quote = 0u8;
    for (i, b) in svg.bytes().enumerate() {
        if quote != 0 {
            if b == quote {
                quote = 0;
            }
        } else if b == b'"' || b == b'\'' {
            quote = b;
        } else if b == b'>' {
            return Some(i);
        }
    }
    None
}

pub(crate) fn extract_svg_dimensions(svg: &str) -> Size<f32> {
    let open = open_tag_end(svg).map_or(svg, |gt| &svg[..gt]);
    let attr_w = read_svg_attr(open, "width").and_then(parse_svg_number);
    let attr_h = read_svg_attr(open, "height").and_then(parse_svg_number);
    let vb = read_svg_attr(open, "viewBox").and_then(parse_viewbox);

    let natural = match (attr_w, attr_h, vb) {
        (Some(w), Some(h), _) => size(w, h),
        (Some(w), None, Some((vw, vh))) => size(w, w * (vh / vw)),
        (None, Some(h), Some((vw, vh))) => size(h * (vw / vh), h),
        (_, _, Some((vw, vh))) => size(vw, vh),
        (Some(w), _, _) => size(w, w * 0.6),
        (_, Some(h), _) => size(h * 1.5, h),
        _ => UNSIZED,
    };
    let drawable = |side: f32| side.is_finite() && side >= 1.0;
    if drawable(natural.width) && drawable(natural.height) {
        natural
    } else {
        UNSIZED
    }
}

fn replace_pct_svg_attr(xml: &str, name: &str, px_val: u32) -> String {
    let Some(gt) = open_tag_end(xml) else {
        return xml.to_string();
    };
    let open = &xml[..gt];
    let Some(val) = read_svg_attr(open, name) else {
        return xml.to_string();
    };
    let needle_dq = format!(r#"{name}="{val}""#);
    let needle_sq = format!(r#"{name}='{val}'"#);
    let replacement = format!(r#"{name}="{px_val}""#);
    if open.contains(&needle_dq) {
        format!(
            "{}{}",
            open.replacen(&needle_dq, &replacement, 1),
            &xml[gt..]
        )
    } else if open.contains(&needle_sq) {
        format!(
            "{}{}",
            open.replacen(&needle_sq, &replacement, 1),
            &xml[gt..]
        )
    } else {
        xml.to_string()
    }
}

fn read_svg_attr<'a>(open_tag: &'a str, name: &str) -> Option<&'a str> {
    let bytes = open_tag.as_bytes();
    let needle = name.as_bytes();
    let mut i = 0;
    while i + needle.len() + 1 < bytes.len() {
        let prev_ok = i == 0 || bytes[i - 1].is_ascii_whitespace();
        if prev_ok && bytes[i..i + needle.len()].eq_ignore_ascii_case(needle) {
            let mut j = i + needle.len();
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if bytes.get(j) == Some(&b'=') {
                j += 1;
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if let Some(&q) = bytes.get(j)
                    && (q == b'"' || q == b'\'')
                {
                    let start = j + 1;
                    if let Some(end) = open_tag[start..].find(q as char) {
                        return Some(&open_tag[start..start + end]);
                    }
                }
            }
        }
        i += 1;
    }
    None
}

fn parse_svg_number(s: &str) -> Option<f32> {
    let t = s.trim();
    if t.ends_with('%') {
        return None;
    }
    number(t.strip_suffix("px").unwrap_or(t)).filter(|n| *n > 0.0)
}

fn parse_viewbox(s: &str) -> Option<(f32, f32)> {
    let nums: Vec<f32> = s
        .split(|c: char| c.is_ascii_whitespace() || c == ',')
        .filter(|t| !t.is_empty())
        .filter_map(number)
        .collect();
    if nums.len() == 4 && nums[2] > 0.0 && nums[3] > 0.0 {
        Some((nums[2], nums[3]))
    } else {
        None
    }
}

fn replace_ascii_case_insensitive(haystack: &str, needle: &str, replacement: &str) -> String {
    let h = haystack.as_bytes();
    let n = needle.as_bytes();
    if n.is_empty() || h.len() < n.len() {
        return haystack.to_string();
    }
    let mut out = String::with_capacity(haystack.len());
    let mut i = 0;
    while i < h.len() {
        if i + n.len() <= h.len() && h[i..i + n.len()].eq_ignore_ascii_case(n) {
            out.push_str(replacement);
            i += n.len();
        } else {
            let ch = haystack[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use super::RasterState;
    use crate::html::tests::show;
    use gpui::{ImageSource, TestAppContext, px};

    fn pixels(html: &str, cx: &mut TestAppContext) -> Vec<u8> {
        let (host, cx) = show(html, cx);
        let state = host.read_with(cx, |host, _| host.state.clone());
        let source = state.read_with(cx, |state, _| {
            let mut pictures = state.media.resolved.values();
            match (pictures.next(), pictures.next()) {
                (Some(RasterState::Ready(picture)), None) => picture.source(),
                _ => panic!("the visual draws one picture"),
            }
        });
        let ImageSource::Custom(lease) = source else {
            panic!("a picture is leased to what draws it");
        };
        let leased = Rc::new(RefCell::new(None));
        let painted = leased.clone();
        cx.draw(
            gpui::Point::default(),
            gpui::size(px(8.0), px(8.0)),
            |_, _| {
                gpui::canvas(
                    |_, _, _| {},
                    move |_, _, window, cx| *painted.borrow_mut() = lease(window, cx),
                )
            },
        );
        let image = leased.take().unwrap().unwrap();
        image.as_bytes(0).unwrap().to_vec()
    }

    #[gpui::test]
    fn an_svg_draws_what_another_defines(cx: &mut TestAppContext) {
        let red = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC";
        let gradient =
            r##"<linearGradient id="red"><stop stop-color="#ff0000"/></linearGradient>"##;
        for (defined, drawn) in [
            (
                r##"<symbol id="dot" viewBox="0 0 1 1"><rect width="1" height="1" fill="#ff0000"/></symbol>"##.to_owned(),
                r##"<use href="#dot"/>"##,
            ),
            (
                format!(r#"<defs><image id="shot" x="-4" y="-4" width="16" height="16" href="{red}"/></defs>"#),
                r##"<use href="#shot"/>"##,
            ),
            (
                format!(r##"<defs>{gradient}<g id="card"><rect width="8" height="8" fill="url(#red)"/></g></defs>"##),
                r##"<use xlink:href="#card" xmlns:xlink="http://www.w3.org/1999/xlink"/>"##,
            ),
            (
                format!("<defs>{gradient}</defs>"),
                r#"<rect class="filled" width="8" height="8"/>"#,
            ),
        ] {
            let html = format!(
                r##"<style>.filled{{fill:url(#red)}}</style>
                <svg width="0" height="0" style="position:absolute">{defined}</svg>
                <svg width="8" height="8">{drawn}</svg>"##
            );
            let pixels = pixels(&html, &mut cx.new_app());
            assert!(
                pixels.chunks(4).all(|pixel| pixel == [0, 0, 255, 255]),
                "{html}: {pixels:?}"
            );
        }
    }

    #[gpui::test]
    fn svg_series_inherit_their_own_colour_from_page_rules(cx: &mut TestAppContext) {
        let html = r##"<style>#plot .first{color:#fff} #plot .second{color:#000}</style>
            <div id="plot"><svg width="8" height="8">
                <g class="first" fill="currentColor"><rect width="8" height="4"/></g>
                <g class="second" fill="currentColor"><rect y="4" width="8" height="4"/></g>
            </svg></div>"##;
        let drawn = pixels(html, cx);
        assert_eq!(&drawn[..4], &[255, 255, 255, 255]);
        assert_eq!(&drawn[drawn.len() - 4..], &[0, 0, 0, 255]);
    }

    #[gpui::test]
    fn an_svg_is_painted_in_a_colour_css_mixes(cx: &mut TestAppContext) {
        let html = r##"<svg width="8" height="8"><rect width="8" height="8"
            fill="color-mix(in srgb, #ffffff 50%, transparent)"/></svg>"##;
        let drawn = pixels(html, cx);
        assert!(
            drawn
                .chunks(4)
                .all(|pixel| pixel[3] > 100 && pixel[3] < 155 && pixel[0] > 100),
            "{drawn:?}"
        );
    }

    #[gpui::test]
    fn an_svg_draws_no_file_it_names(cx: &mut TestAppContext) {
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(8, 8, image::Rgba([255, 0, 0, 255]))
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let path = std::env::temp_dir().join(format!("tcode-html-{}.png", std::process::id()));
        std::fs::write(&path, png.get_ref()).unwrap();
        let svg = |attribute: &str, href: &str| {
            format!(
                r#"<svg width="8" height="8" xmlns:x="http://www.w3.org/1999/xlink">
                   <image {attribute}="{href}" width="8" height="8"/></svg>"#
            )
        };
        let file = path.to_str().unwrap();
        let named = [
            svg("href", file),
            svg("xlink:href", file),
            svg("x:href", file),
            svg("href", &format!("file://{file}")),
            format!(
                r#"<img src="data:image/svg+xml,{}">"#,
                svg("href", file).replace('"', "'").replace('#', "%23")
            ),
            format!(
                r#"<img src="data:image/svg+xml,<!DOCTYPE svg [<!ENTITY f '{file}'>]>{}">"#,
                svg("href", "&f;").replace('"', "'").replace('#', "%23")
            ),
        ];
        let blank = |pixels: &[u8]| pixels.iter().all(|byte| *byte == 0);
        for html in named {
            let mut cx = cx.new_app();
            let (host, vcx) = show(&html, &mut cx);
            let state = host.read_with(vcx, |host, _| host.state.clone());
            let failed = state.read_with(vcx, |state, _| {
                let mut pictures = state.media.resolved.values();
                matches!(
                    (pictures.next(), pictures.next()),
                    (Some(RasterState::Failed(_)), None)
                )
            });
            assert!(
                failed || blank(&pixels(&html, &mut cx.new_app())),
                "{html} drew the file"
            );
        }
        use base64::Engine as _;
        let inline = format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(png.get_ref())
        );
        assert!(!blank(&pixels(&svg("href", &inline), cx)));
        std::fs::remove_file(&path).unwrap();
    }
}
