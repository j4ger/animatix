# 3D depth and clearance

## Z separation and flush faces

Never place wheels, plates, face artwork or other solids at identical coordinates. Coplanar faces, or a `Box3D`/`Cylinder` overlap thinner than its depth, can z-fight. Give attached parts a clear positive offset of at least 4-8 model units, or keep their occupied ranges disjoint. Offset a plate outward from a box face instead of drawing both on the same plane.

Inspect on the authoring side: model X points right, Y toward the observer and Z up. A thin hub, washer, wheel and cap need distinct Y or Z layers. Do not disguise a depth collision with draw order; camera turns can reverse which surface wins.

## Captions outside the 3D silhouette

Treat `Space3D` as a 2D actor whose projected bounds move with the camera. Reserve top or bottom horizontal caption bands, or side margins, completely outside the union of its projected silhouette for the entire orbit or move. Check keyframes and in-between poses, not only rest. Do not center the space behind a title or callout and assume transparency is enough; the model will eventually cover it.

## Swept volumes for linkages

For arms, booms, buckets and pistons, inspect the swept arc at four poses: retracted, mid-stroke, peak extension and settled. At each pose check child-to-base, child-to-parent and sibling-link intersections, plus bucket-to-ground or bucket-to-frame passes. A flat 2D bounds check can stay green while a link pierces a base plate or another link in depth.

## Fixed-time inspection

Pick the peak and closest-pass times from the motion, then render each exact pose:

```sh
animatix render boom.amx --time 2.4 -o peak.png
animatix audit boom.amx --candidates --brief --run-dir review
animatix audit boom.amx --verify-frames clearance-plan.json --run-dir review --brief
```

`spatial.clearance` is Info-level and surfaced when passing `--candidates` to `animatix audit` on 3D scenes; it names the checked solid pair, its sampled time, and the nearest separation or overlap it measured. Use it to locate risky frames, then inspect the rendered frame at delivery size. It is sampled evidence, not proof that every in-between pose is clear.
