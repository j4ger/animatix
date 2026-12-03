# eparts

`eparts` is a domain-free collection of themed egui widgets and design tokens.
It is immediate-mode: the application owns values and passes mutable references
to each widget on every frame. The crate currently targets egui `0.37`.

## Use from an egui application

Add the crate as a normal dependency and configure the context once during app
startup. With egui's `default_fonts` feature, `register_font_families` adds
the icon font and the aliases used by `TextRole` to the default font set.
Applications with their own `egui::FontDefinitions` can call
`eparts::tokens::typography::install_font_definitions(&mut fonts)` before
`ctx.set_fonts(fonts)` to keep their custom faces and fallbacks.

```rust,ignore
use eparts::{Button, HostSetup, MotionPreference, Theme};
use eparts::tokens::spatial::Density;
use eparts::tokens::typography::register_font_families;
use eparts::widget::TextField;

fn configure(ctx: &egui::Context) {
    register_font_families(ctx);
    let theme = Theme::dark();
    HostSetup::new(theme, true, Density::Default, MotionPreference::Full).apply(ctx);
}

fn view(ui: &mut egui::Ui, text: &mut String) {
    ui.add(Button::primary("Apply"));
    TextField::new(text).placeholder("Type something…").show(ui);
}
```

Widgets are split between `impl egui::Widget` (`ui.add(...)`) and a
closure/rich-response `.show(ui, ...)` entry point. See the module-level docs
and the `gallery` example for the complete surface.

Use `ResultList` for a scrollable set of search results or suggestions. Keep a
`ResultListState` alongside the host's input. Pass input to its `handle_input`
while that input is active, then render the ordered items with `show`. Keyboard
and pointer activation both give the caller an index into that order. The host
supplies filtering, labels and any optional icons and details.

## Independent consumer smoke check

[`examples/consumer_smoke.rs`](examples/consumer_smoke.rs) is an external-style
consumer target: it imports `eparts` as a dependency and exercises
`HostSetup`, `FormRow`, inputs, `Select`, `ResultList`, `icon_menu`, popovers, and a modal
without touching private crate modules or creating a native window. The same
rendering function is a headless test.

From the repository checkout:

```sh
cargo test --locked -p eparts --example consumer_smoke
cargo run --locked -p eparts --example consumer_smoke
```

The example intentionally does not add a second manifest or lockfile. To try
the library from another app, use a separate manifest outside this checkout
with `eparts = { path = ".../crates/eparts" }`; keep that app's lockfile out of
the repository.

For Linux workspace/GUI checks, use the repository's pinned development shell
(`nix develop`, or `/workspace/animatix-setup/nix` in the managed Cloud setup),
which supplies Rust, `pkg-config`, and ALSA. The headless consumer itself does
not need an audio device or a display. A nested Cloud Nix container does not
provide validated desktop display/GPU evidence, so the `gallery` window still
needs a host with a working egui backend for visual review.
