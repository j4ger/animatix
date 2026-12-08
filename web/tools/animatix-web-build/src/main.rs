//! Build-time font metadata generator, never linked into a player.

mod fonts;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("fonts") if args.len() == 2 => fonts::emit(&args[1]),
        _ => Err("usage: animatix-web-build fonts FONT_DIR".into()),
    }
}
