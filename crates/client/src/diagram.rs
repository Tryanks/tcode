use mermaid_rs_renderer::{
    LayoutConfig, Theme, compute_layout, measure_svg_dimensions, parse_mermaid_strict, render_svg,
};

/// Lay out a Mermaid fence using the same renderer and themes on every native client.
pub fn render(source: &str, dark: bool) -> Result<serde_json::Value, String> {
    let mut theme = if dark { Theme::dark() } else { Theme::modern() };
    theme.background = "transparent".into();
    let config = LayoutConfig::default();
    let parsed = parse_mermaid_strict(source).map_err(|error| error.to_string())?;
    let layout = compute_layout(&parsed.graph, &theme, &config);
    let size = measure_svg_dimensions(&layout, &config, None);
    Ok(serde_json::json!({
        "svg": render_svg(&layout, &theme, &config),
        "width": size.width,
        "height": size.height,
    }))
}

#[cfg(test)]
mod tests {
    #[test]
    fn native_diagram_has_both_layout_and_vector_content() {
        let diagram = super::render("flowchart LR\nA[First] --> B[Second]", false).unwrap();
        assert!(diagram["width"].as_f64().unwrap() > 0.);
        assert!(diagram["height"].as_f64().unwrap() > 0.);
        assert!(diagram["svg"].as_str().unwrap().contains("First"));
    }
}
