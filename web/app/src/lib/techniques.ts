// Techniques are creator intents, not a second feature reference.
export const techniques = [
  {
    id: 'reveal', file: 'technique-reveal', title: 'Bring an idea into view',
    goal: 'Let the viewer understand one relationship at a time.',
    explanation: 'The object appears first, then its name, then its connection. Fade-in reveals a filled object; draw-in traces a line. Explicit # markers make the reading order easy to edit.',
    exercise: 'Move the connection earlier. Does the viewer still have time to understand the point?',
    rule: 'The completed composition remains visible. An entrance is not an excuse to erase the ending.',
  },
  {
    id: 'focus', file: 'technique-focus', title: 'Direct attention',
    goal: 'Highlight one item without losing the surrounding context.',
    explanation: 'Opacity lowers the neighbours while colour and a small underline identify the active item. The underline gives a second cue besides colour. The layout never shifts.',
    exercise: 'Change which item receives the focus. Keep the underline and contrast changes synchronized.',
    rule: 'Use one clear hierarchy. Do not make every object pulse or compete at once.',
  },
  {
    id: 'stagger', file: 'technique-stagger', title: 'Build a rhythm',
    goal: 'Turn repeated entrances into a deliberate reading order.',
    explanation: 'stagger_each gives the five generated dots identical 600 ms fades. Each fade starts 300 ms after the previous one.',
    exercise: 'Try a 150 ms interval, then 600 ms. Compare overlap with one-at-a-time entrances.',
    rule: 'Time offsets should reveal structure, not simply make a scene busier.',
  },
  {
    id: 'labels', file: 'technique-labels', title: 'Keep a label attached',
    goal: 'Keep a moving subject and its annotation in a stable relationship.',
    explanation: 'One time-derived x position drives the point, the leader line and the label. Their vertical offsets remain fixed. Clamping progress leaves a readable resting frame after the motion.',
    exercise: 'Change the destination once in the shared expression. All three elements should still agree.',
    rule: 'Derive related geometry from shared values instead of copying independent keyframes.',
  },
  {
    id: 'sketch', file: 'technique-sketch', title: 'Style vectors with built-in render presets',
    goal: 'Switch clean geometry into sketch, risograph, blueprint, ink, or chalk with a single render_style property.',
    explanation: 'render_style bundles deterministic wobble, fill_style (hachure, dots, wash), fill_offset, stroke_overshoot, and variable-width stroke_brush (tapered, calligraphy, chalk) on any actor, Group, or scene config.',
    exercise: 'Swap render_style between sketch, risograph, blueprint, ink, and chalk, or change stroke_brush to calligraphy.',
    rule: 'Pick a render_style that reinforces the subject—blueprint for schematics, ink or risograph for editorial art—without obscuring labels.',
  },
  {
    id: 'text-path', file: 'technique-text-path', title: 'Flow text along a curve',
    goal: 'Attach typography directly to a Path or Ellipse and animate it along the arc.',
    explanation: 'text_path binds a Text actor to a sibling shape. path_align sets alignment, path_offset slides glyphs smoothly along the curve, and path_upright keeps circular labels readable.',
    exercise: 'Animate path_offset from 0 to 1 on a closed Ellipse and toggle path_upright to compare readability.',
    rule: 'Keep path labels short enough to stay clear of tight bends and sharp corners.',
  },
  {
    id: 'data-coords', file: 'technique-data-coords', title: 'Anchor annotations in data space',
    goal: 'Place markers and labels inside a Graph using mathematical coordinates instead of pixels.',
    explanation: 'Setting coord: data on a Graph child maps its at position through the plot domain automatically. Resizing the graph or changing padding never drifts the marker off the curve.',
    exercise: 'Change x_domain or graph padding and confirm the coord: data markers stay locked to the curve.',
    rule: 'Never hand-compute pixel offsets for plot annotations when coord: data can bind them to the math.',
  },
  {
    id: 'mask', file: 'technique-mask', title: 'Reveal with a vector mask',
    goal: 'Clip any subtree to an animated Rect or Ellipse window for crisp wipes and spotlights.',
    explanation: 'Mask designates one direct child via clip: as the visible window. Animating that child’s size or at reveals or pans across the underlying composition without moving the content itself.',
    exercise: 'Swap the spotlight Ellipse for a rounded Rect or animate both size and position together.',
    rule: 'Animate the mask window rather than counter-animating every child inside the reveal.',
  },
];
