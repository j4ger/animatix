import {localizedPath, type Language} from './language';
export {works} from './gallery';

export const base = import.meta.env.BASE_URL.replace(/\/$/, '');
export const url = (path: string) => `${base}/${path.replace(/^\//, '')}`;
export const sceneUrl = (id: string) => url(`content/scenes/${id}.amx`);
export const pageUrl = (language: Language, path = '') => localizedPath(base, language, path);
export const github = 'https://github.com/j4ger/animatix';
export const lessons = [
  { id: 'make-something-move', explanation: 'The # marker chooses when an instruction starts. The bracket gives its duration; ease-in-out changes the pace, not the destination.', title: 'Make something move', file: 'first-move', goal: 'Give one object a starting point and a moment to change.', exercise: 'Change the destination. Run it again. Notice what stays the same.' },
  { id: 'compose-a-scene', explanation: 'Row places its children and gap controls their spacing. Group rotates the resulting composition as one object, so the three shapes stay together.', title: 'Compose a scene', file: 'compose', goal: 'Make positions relate to one another, not just to the canvas.', exercise: 'Change the spacing while keeping the composition balanced.' },
  { id: 'repeat-with-intent', explanation: 'The loop creates twelve actors. Each uses the same expression, but its index adds a small delay. Grid keeps their positions orderly while scale changes.', title: 'Repeat with intent', file: 'repeat', goal: 'Write one rule and let an array carry it across a scene.', exercise: 'Change the delay between elements. Which rhythm reads best?' },
  { id: 'values-drive-motion', explanation: 'always is evaluated from the current scene time t, in seconds. Sine and cosine place the point on the ring, so seeking to a time gives the same position as playing to it.', title: 'Let values drive motion', file: 'values', goal: 'Connect a visible change to a continuous value with always.', exercise: 'Adjust the speed. Keep the relationship between the shapes intact.' },
  { id: 'structure-time', explanation: 'Absolute # markers separate three entrances from a shared final movement. A pause is an interval with no change, not an extra effect.', title: 'Give time a structure', file: 'timing', goal: 'Use time markers to separate movement from a deliberate pause.', exercise: 'Extend the pause without changing the movement itself.' },
  { id: 'finish-and-share', explanation: 'Resolution and duration define the output. Nothing disappears at the end: the final frame can stand on its own as a still image.', title: 'Finish and share', file: 'finish', goal: 'Leave a readable final composition, then take the source with you.', exercise: 'Download the AMX and open it in the native app. Audio and export support depend on your build.' },
];
