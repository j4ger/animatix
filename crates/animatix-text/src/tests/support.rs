use std::path::Path;

pub(crate) fn font_bytes(name: &str) -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/fonts").join(name);
    std::fs::read(path).expect("font fixture is readable")
}

#[cfg(not(feature = "bundled-fonts"))]
pub(crate) fn load_font(ctx: &mut crate::FontContext, name: &str) {
    ctx.load_font_bytes(font_bytes(name));
}
