# Jitter examples in AMX

This scene recreates Jitter's kinetic mask-split and RGB glitch text reveal templates with deterministic vector `Mask` apertures and a `ChromaticAberration` filter pass.

| AMX scene | Upstream reference | What to look for |
| --- | --- | --- |
| [Kinetic mask & glitch reveal](kinetic-mask-reveal.amx) | [Drop It Like It's Hot: Mask](https://jitter.video/template/drop-it-like-it-s-hot-mask/) · [Glitch 01](https://jitter.video/template/glitch-01-text-reveal/) | Three display lines slice out of tight horizontal `Mask` windows with staggered timing, punctuated by two transient `ChromaticAberration` bursts that return cleanly to zero. |
