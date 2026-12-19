# Mesh import demo assets

The avocado geometry and embedded artwork originated with Microsoft. Khronos distributes the [original Avocado model](https://github.com/KhronosGroup/glTF-Sample-Assets/tree/main/Models/Avocado) under [CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/).

- `avocado.glb` keeps the original geometry and UVs. The embedded base-color image was resized and encoded as JPEG. The normal and metallic/roughness maps were removed.
- `avocado.stl` uses the same triangle mesh with the GLB node transform and +Z-up conversion baked into the vertices.
- `contours.png` is an original contour-map texture made for the demo and dedicated to the public domain under CC0 1.0.
- `valve-assembly.glb` is an original low-poly four-node assembly used to show named-node selection, part motion, anchors, and per-node texture replacement. It has no external dependencies and is dedicated to the public domain under CC0 1.0.
