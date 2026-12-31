// Adapted from Fuju.storage.wgsl, eimsound/Fuju. Copyright 2026 Tryanks, Apache-2.0.
// Only the definitions used by the Rust scene pipelines are included.

@group(0) @binding(1) var<storage, read> quads: array<Quad>;
@group(0) @binding(2) var<storage, read> sprites: array<MonoSprite>;
@group(0) @binding(3) var<storage, read> clips: array<ClipRect>;
@group(0) @binding(4) var<storage, read> shadows: array<Shadow>;
@group(0) @binding(6) var<storage, read> poly_sprites: array<PolySprite>;

fn load_quad(index: u32) -> Quad {
    return quads[index];
}

fn load_sprite(index: u32) -> MonoSprite {
    return sprites[index];
}

fn load_clip(index: u32) -> ClipRect {
    return clips[index];
}

fn load_shadow(index: u32) -> Shadow {
    return shadows[index];
}

fn load_poly_sprite(index: u32) -> PolySprite {
    return poly_sprites[index];
}
