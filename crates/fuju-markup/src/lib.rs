//! Local rendering shared by native Tcode and its browser worker.
use latex_rust::{
    Color, Dim, MathFont, MathStyle, SvgOptions, layout, parse, render_svg_with_metrics,
};
use serde_json::{Value, json};
use std::panic::{AssertUnwindSafe, catch_unwind};

mod highlight;

#[cfg(target_arch = "wasm32")]
mod wasm;

pub fn render(kind: &str, args: &Value) -> Result<Value, String> {
    let source = args["source"].as_str().ok_or("Missing markup source.")?;
    let dark = args["dark"].as_bool().unwrap_or(false);
    catch_unwind(AssertUnwindSafe(|| match kind {
        "math" => math(source, args["display"].as_bool().unwrap_or(false), dark),
        "highlight" => highlight::highlight(source, args["language"].as_str().unwrap_or(""), dark),
        _ => Err("Unknown markup format.".into()),
    }))
    .map_err(|_| "Unable to render markup.".to_owned())?
}

fn math(source: &str, display: bool, dark: bool) -> Result<Value, String> {
    // Bound the parser, layout and outlined glyph output for an individual agent-supplied formula.
    if source.len() > 8 * 1024 {
        return Err("Formula is too long.".into());
    }
    let ast = parse(source).map_err(|e| e.to_string())?;
    thread_local! { static FONT: Option<MathFont> = MathFont::stix_two_math().ok(); }
    FONT.with(|font| {
        let font = font.as_ref().ok_or("Missing STIX Two Math font.")?;
        let style = if display { MathStyle::Display } else { MathStyle::Text };
        let tree = layout(&ast, font, style).map_err(|e| e.to_string())?;
        let options = SvgOptions {
            color: if dark { Color::rgb(241, 241, 241) } else { Color::rgb(30, 30, 30) },
            display,
            ..SvgOptions::default()
        };
        let image = render_svg_with_metrics(&tree, font, &options).map_err(|e| e.to_string())?;
        // The resvg renderer consumes local XML, with glyph outlines from the embedded font.
        // TeX source is never interpolated into the resulting SVG.
        let px = |pt: &Dim| f32::from_bits(pt.to_ieee32_bits()) * (96. / 72.);
        let width = px(&image.width_pt);
        let height = px(&image.height_pt);
        if image.svg.len() > 4 * 1024 * 1024 || !width.is_finite() || !height.is_finite()
            || width > 16384. || height > 4096. {
            return Err("Formula is too large to display.".into());
        }
        Ok(json!({"svg":image.svg, "width":width, "height":height, "baseline":px(&image.baseline_pt)}))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formula_returns_self_contained_glyphs_and_baseline() {
        let result = render("math", &json!({"source":r"\frac{1}{x^2}", "display":true})).unwrap();
        let svg = result["svg"].as_str().unwrap();
        assert!(svg.contains("<path"));
        assert!(!svg.contains("<script"));
        assert!(result["baseline"].as_f64().unwrap() > 0.);
        assert!(result["height"].as_f64().unwrap() > result["baseline"].as_f64().unwrap());
    }

    #[test]
    fn excessive_or_invalid_math_fails_without_an_image() {
        assert!(render("math", &json!({"source":"x".repeat(8193)})).is_err());
        assert!(render("math", &json!({"source":r"\frac{"})).is_err());
    }
}
