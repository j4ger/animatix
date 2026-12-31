//! Native binary and ASCII STL reader producing a `ConvertedAssembly`.

use super::{ConvertedAssembly, ConvertedPart, compute_bounds};

fn face_normal(a: [f32; 3], b: [f32; 3], c: [f32; 3]) -> [f32; 3] {
    let ab = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let ac = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
    let cross = [
        ab[1] * ac[2] - ab[2] * ac[1],
        ab[2] * ac[0] - ab[0] * ac[2],
        ab[0] * ac[1] - ab[1] * ac[0],
    ];
    let len = (cross[0] * cross[0] + cross[1] * cross[1] + cross[2] * cross[2]).sqrt();
    if len > 1e-12 && len.is_finite() {
        [cross[0] / len, cross[1] / len, cross[2] / len]
    } else {
        [0.0, 0.0, 1.0]
    }
}

fn valid_normal(n: [f32; 3]) -> Option<[f32; 3]> {
    if n.iter().any(|c| !c.is_finite()) {
        return None;
    }
    let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
    if len > 1e-6 {
        Some([n[0] / len, n[1] / len, n[2] / len])
    } else {
        None
    }
}

fn is_binary_stl(bytes: &[u8]) -> bool {
    if bytes.len() < 84 {
        return false;
    }
    let tri_count = u32::from_le_bytes([bytes[80], bytes[81], bytes[82], bytes[83]]) as usize;
    match tri_count.checked_mul(50).and_then(|n| n.checked_add(84)) {
        Some(expected) => expected == bytes.len(),
        None => false,
    }
}

fn read_f32_le(bytes: &[u8], offset: usize) -> Result<f32, String> {
    let slice = bytes.get(offset..offset + 4).ok_or("unexpected end of binary STL data")?;
    let val = f32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]);
    if !val.is_finite() {
        return Err("binary STL contains non-finite coordinate".into());
    }
    Ok(val)
}

fn parse_binary_stl(bytes: &[u8], default_name: &str) -> Result<ConvertedPart, String> {
    let tri_count = u32::from_le_bytes([bytes[80], bytes[81], bytes[82], bytes[83]]) as usize;
    if tri_count == 0 {
        return Err("binary STL contains no triangles".into());
    }

    let mut positions = Vec::with_capacity(tri_count * 3);
    let mut normals = Vec::with_capacity(tri_count * 3);
    let mut indices = Vec::with_capacity(tri_count * 3);

    for i in 0..tri_count {
        let base = 84 + i * 50;
        let raw_n = [
            read_f32_le(bytes, base)?,
            read_f32_le(bytes, base + 4)?,
            read_f32_le(bytes, base + 8)?,
        ];
        let v0 = [
            read_f32_le(bytes, base + 12)?,
            read_f32_le(bytes, base + 16)?,
            read_f32_le(bytes, base + 20)?,
        ];
        let v1 = [
            read_f32_le(bytes, base + 24)?,
            read_f32_le(bytes, base + 28)?,
            read_f32_le(bytes, base + 32)?,
        ];
        let v2 = [
            read_f32_le(bytes, base + 36)?,
            read_f32_le(bytes, base + 40)?,
            read_f32_le(bytes, base + 44)?,
        ];
        let n = valid_normal(raw_n).unwrap_or_else(|| face_normal(v0, v1, v2));
        let start = positions.len() as u32;
        positions.extend_from_slice(&[v0, v1, v2]);
        normals.extend_from_slice(&[n, n, n]);
        indices.extend_from_slice(&[start, start + 1, start + 2]);
    }

    let (bounds_min, bounds_max) = compute_bounds(&positions)?;
    Ok(ConvertedPart {
        name: default_name.to_string(),
        positions,
        normals,
        indices,
        base_color: Some([0.75, 0.78, 0.82, 1.0]),
        bounds_min,
        bounds_max,
    })
}

fn parse_vec3_tokens(tokens: &[&str], context: &str) -> Result<[f32; 3], String> {
    if tokens.len() < 3 {
        return Err(format!("invalid ASCII STL {context}: expected 3 numbers"));
    }
    let parse = |s: &str| -> Result<f32, String> {
        let v = s
            .parse::<f32>()
            .map_err(|_| format!("invalid ASCII STL number '{s}' in {context}"))?;
        if !v.is_finite() {
            return Err(format!("non-finite ASCII STL value in {context}"));
        }
        Ok(v)
    };
    Ok([parse(tokens[0])?, parse(tokens[1])?, parse(tokens[2])?])
}

fn parse_ascii_stl(bytes: &[u8], default_name: &str) -> Result<ConvertedPart, String> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| "STL file is neither valid binary STL nor UTF-8 ASCII STL".to_string())?;
    let mut name = default_name.to_string();
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut indices = Vec::new();
    let mut pending_normal: Option<[f32; 3]> = None;
    let mut tri_verts: Vec<[f32; 3]> = Vec::with_capacity(3);

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let parts: Vec<&str> = line.split_whitespace().collect();
        match parts[0].to_ascii_lowercase().as_str() {
            "solid" => {
                if parts.len() > 1 {
                    let candidate = parts[1..].join("_");
                    if !candidate.is_empty() {
                        name = candidate;
                    }
                }
            },
            "facet" => {
                tri_verts.clear();
                pending_normal = if parts.len() >= 5 && parts[1].eq_ignore_ascii_case("normal") {
                    let n = parse_vec3_tokens(&parts[2..], "facet normal")?;
                    valid_normal(n)
                } else {
                    None
                };
            },
            "vertex" => {
                let v = parse_vec3_tokens(&parts[1..], "vertex")?;
                tri_verts.push(v);
            },
            "endfacet" => {
                if tri_verts.len() != 3 {
                    return Err(format!(
                        "invalid ASCII STL facet: expected 3 vertices, got {}",
                        tri_verts.len()
                    ));
                }
                let [v0, v1, v2] = [tri_verts[0], tri_verts[1], tri_verts[2]];
                let n = pending_normal.unwrap_or_else(|| face_normal(v0, v1, v2));
                let start = positions.len() as u32;
                positions.extend_from_slice(&[v0, v1, v2]);
                normals.extend_from_slice(&[n, n, n]);
                indices.extend_from_slice(&[start, start + 1, start + 2]);
                tri_verts.clear();
                pending_normal = None;
            },
            _ => {},
        }
    }

    if indices.is_empty() {
        return Err("ASCII STL contains no triangles".into());
    }
    let (bounds_min, bounds_max) = compute_bounds(&positions)?;
    Ok(ConvertedPart {
        name,
        positions,
        normals,
        indices,
        base_color: Some([0.75, 0.78, 0.82, 1.0]),
        bounds_min,
        bounds_max,
    })
}

/// Decode a binary or ASCII STL byte buffer into a single-part `ConvertedAssembly`.
pub fn read_stl_bytes(bytes: &[u8], default_name: &str) -> Result<ConvertedAssembly, String> {
    let part = if is_binary_stl(bytes) {
        parse_binary_stl(bytes, default_name)?
    } else {
        parse_ascii_stl(bytes, default_name)?
    };
    let name = part.name.clone();
    ConvertedAssembly::from_parts(name, vec![part])
}
