function covers(face, codepoint) {
  return (face.coverage ?? []).some(([start, end]) => codepoint >= start && codepoint <= end);
}

function key(value, fallback) {
  return String(value ?? fallback).toLowerCase();
}

function variableWeightAxis(face) {
  return face.axes?.find((axis) => axis.tag === "wght") ?? null;
}

function normalizeStyle(style) {
  const lowered = key(style, "normal");
  return ["italic", "oblique"].includes(lowered) ? "italic" : lowered;
}

function normalizedStyle(face) {
  return normalizeStyle(face.style);
}

function supportsStyle(face, style) {
  return normalizedStyle(face) === normalizeStyle(style);
}

function selectForWeight(faces, weight) {
  const exactStatic = faces.find(
    (face) => Number(face.weight) === weight && !variableWeightAxis(face),
  );
  if (exactStatic) return exactStatic;
  const variable = faces.find((face) => {
    const axis = variableWeightAxis(face);
    return axis && weight >= axis.min && weight <= axis.max;
  });
  if (variable) return variable;
  const distance = (face) => {
    const axis = variableWeightAxis(face);
    if (axis) return weight < axis.min ? axis.min - weight : weight > axis.max ? weight - axis.max : 0;
    return Math.abs(Number(face.weight) - weight);
  };
  let nearest;
  for (const face of faces) {
    if (!nearest || distance(face) < distance(nearest)) nearest = face;
  }
  return nearest;
}

function selectForStyle(faces, style) {
  const exact = faces.filter((face) => supportsStyle(face, style));
  if (exact.length) return exact;
  const normal = faces.filter((face) => supportsStyle(face, "normal"));
  if (normal.length) return normal;
  return faces.length ? [faces[0]] : [];
}

/** Resolve requested primary faces first, then add a coverage fallback per missing glyph. */
export function selectFontFaces(runtime, requirements) {
  const faces = runtime.manifest.fonts?.faces ?? [];
  const requestedFamilies = new Set((requirements?.families ?? []).map((name) => key(name, "")));
  const requestedWeights = [...new Set((requirements?.weights?.length ? requirements.weights : [400]).map(Number))];
  const requestedStyles = [...new Set((requirements?.styles?.length ? requirements.styles : ["normal"]).map((style) => key(style, "normal")))];
  const cps = [...new Set([...(requirements?.text ?? "")].map((char) => char.codePointAt(0)))];
  const dynamic = requirements?.dynamic === true;
  // Normalized lowercase counterpart of `animatix_text::font_context::DEFAULT_FONT_FAMILY`.
  const DEFAULT_FONT_FAMILY_KEY = "open sans";
  const families = requestedFamilies.size
    ? [...requestedFamilies]
    : (cps.length || dynamic ? [DEFAULT_FONT_FAMILY_KEY] : []);
  if (!families.length) return [];

  const faceById = new Map(faces.map((face) => [face.id, face]));
  const selected = new Set();
  for (const family of families) {
    const available = faces.filter((face) => key(face.family, "") === family);
    if (dynamic) {
      const byStyle = new Map();
      for (const face of available) {
        const style = normalizedStyle(face);
        let group = byStyle.get(style);
        if (!group) {
          group = [];
          byStyle.set(style, group);
        }
        group.push(face);
      }
      for (const styleFaces of byStyle.values()) {
        const variableFaces = styleFaces.filter((face) => variableWeightAxis(face));
        for (const face of (variableFaces.length ? variableFaces : styleFaces)) {
          selected.add(face.id);
        }
      }
    } else {
      for (const requestedStyle of requestedStyles) {
        const styleFaces = selectForStyle(available, requestedStyle);
        for (const weight of requestedWeights) {
          const face = selectForWeight(styleFaces, weight);
          if (face) selected.add(face.id);
        }
      }
    }
  }

  if (!dynamic) {
    const selectedFaces = [...selected].map((id) => faceById.get(id)).filter(Boolean);
    const variableFaces = selectedFaces.filter((face) => variableWeightAxis(face));
    for (const face of selectedFaces) {
      if (variableWeightAxis(face)) continue;
      const weight = Number(face.weight);
      if (!Number.isFinite(weight)) continue;
      const family = key(face.family, "");
      const style = normalizedStyle(face);
      const covered = variableFaces.some((varFace) => {
        if (varFace.id === face.id) return false;
        if (key(varFace.family, "") !== family || normalizedStyle(varFace) !== style) return false;
        const axis = variableWeightAxis(varFace);
        return axis && weight >= axis.min && weight <= axis.max;
      });
      if (covered) selected.delete(face.id);
    }
  }

  const fallbackIds = runtime.manifest.fonts?.fallbacks ?? [];
  const fallbackFaces = fallbackIds.map((id) => faceById.get(id)).filter(Boolean);
  for (const cp of cps) {
    if ([...selected].some((id) => {
      const face = faceById.get(id);
      return face && covers(face, cp);
    })) continue;
    const fallback = fallbackFaces.find((face) => covers(face, cp));
    if (fallback) selected.add(fallback.id);
  }
  if (dynamic) for (const face of fallbackFaces) selected.add(face.id);
  return faces.filter((face) => selected.has(face.id));
}
