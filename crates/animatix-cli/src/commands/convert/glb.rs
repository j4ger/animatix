//! Self-contained GLB 2.0 (binary glTF) writer.
//!
//! Writes a spec-compliant 12-byte GLB header followed by a 4-byte-aligned JSON
//! chunk (padded with `0x20`) and a 4-byte-aligned BIN chunk (padded with
//! `0x00`). Materials are always `OPAQUE` to match Animatix's `Mesh3D` loader.

use serde_json::{Value, json};

use super::ConvertedAssembly;

const GLB_MAGIC: &[u8; 4] = b"glTF";
const GLB_VERSION: u32 = 2;
const CHUNK_TYPE_JSON: u32 = 0x4E4F_534A; // "JSON"
const CHUNK_TYPE_BIN: u32 = 0x004E_4942; // "BIN\0"
const COMPONENT_TYPE_UNSIGNED_INT: u32 = 5125;
const COMPONENT_TYPE_FLOAT: u32 = 5126;
const TARGET_ARRAY_BUFFER: u32 = 34962;
const TARGET_ELEMENT_ARRAY_BUFFER: u32 = 34963;

fn pad_to_4(buf: &mut Vec<u8>, byte: u8) {
    let rem = buf.len() % 4;
    if rem != 0 {
        buf.resize(buf.len() + (4 - rem), byte);
    }
}

fn push_bytes(bin: &mut Vec<u8>, bytes: &[u8]) -> (usize, usize) {
    pad_to_4(bin, 0x00);
    let offset = bin.len();
    bin.extend_from_slice(bytes);
    let length = bytes.len();
    pad_to_4(bin, 0x00);
    (offset, length)
}

/// Encode a `ConvertedAssembly` into a self-contained GLB 2.0 binary buffer.
pub fn write_glb(assembly: &ConvertedAssembly) -> Result<Vec<u8>, String> {
    if assembly.parts.is_empty() {
        return Err("cannot write GLB: assembly has no parts".into());
    }

    let mut bin: Vec<u8> = Vec::new();
    let mut buffer_views: Vec<Value> = Vec::new();
    let mut accessors: Vec<Value> = Vec::new();
    let mut materials: Vec<Value> = Vec::new();
    let mut meshes: Vec<Value> = Vec::new();
    let mut nodes: Vec<Value> = Vec::new();
    let mut scene_nodes: Vec<usize> = Vec::new();

    for (part_idx, part) in assembly.parts.iter().enumerate() {
        if part.positions.is_empty() || part.indices.is_empty() {
            return Err(format!("part '{}' has empty geometry", part.name));
        }
        if part.normals.len() != part.positions.len() {
            return Err(format!(
                "part '{}' normal count ({}) does not match position count ({})",
                part.name,
                part.normals.len(),
                part.positions.len()
            ));
        }
        if part.indices.len() % 3 != 0 {
            return Err(format!(
                "part '{}' index count ({}) is not a multiple of 3",
                part.name,
                part.indices.len()
            ));
        }

        // Convert CAD/STL +Z-up coordinates into glTF 2.0 +Y-up: (x, y, z) -> (x, z, -y).
        let mut gltf_min = [f32::INFINITY; 3];
        let mut gltf_max = [f32::NEG_INFINITY; 3];
        let mut pos_bytes = Vec::with_capacity(part.positions.len() * 12);
        for p in &part.positions {
            if !p.iter().all(|c| c.is_finite()) {
                return Err(format!("part '{}' contains non-finite vertex position", part.name));
            }
            let q = [p[0], p[2], -p[1]];
            for axis in 0..3 {
                gltf_min[axis] = gltf_min[axis].min(q[axis]);
                gltf_max[axis] = gltf_max[axis].max(q[axis]);
                pos_bytes.extend_from_slice(&q[axis].to_le_bytes());
            }
        }
        let (pos_offset, pos_len) = push_bytes(&mut bin, &pos_bytes);
        let pos_view_idx = buffer_views.len();
        buffer_views.push(json!({
            "buffer": 0,
            "byteOffset": pos_offset,
            "byteLength": pos_len,
            "target": TARGET_ARRAY_BUFFER,
        }));
        let pos_acc_idx = accessors.len();
        accessors.push(json!({
            "bufferView": pos_view_idx,
            "byteOffset": 0,
            "componentType": COMPONENT_TYPE_FLOAT,
            "count": part.positions.len(),
            "type": "VEC3",
            "min": [gltf_min[0], gltf_min[1], gltf_min[2]],
            "max": [gltf_max[0], gltf_max[1], gltf_max[2]],
        }));

        // Write NORMAL bytes in glTF +Y-up basis.
        let mut nrm_bytes = Vec::with_capacity(part.normals.len() * 12);
        for n in &part.normals {
            if !n.iter().all(|c| c.is_finite()) {
                return Err(format!("part '{}' contains non-finite vertex normal", part.name));
            }
            let q = [n[0], n[2], -n[1]];
            for c in q {
                nrm_bytes.extend_from_slice(&c.to_le_bytes());
            }
        }
        let (nrm_offset, nrm_len) = push_bytes(&mut bin, &nrm_bytes);
        let nrm_view_idx = buffer_views.len();
        buffer_views.push(json!({
            "buffer": 0,
            "byteOffset": nrm_offset,
            "byteLength": nrm_len,
            "target": TARGET_ARRAY_BUFFER,
        }));
        let nrm_acc_idx = accessors.len();
        accessors.push(json!({
            "bufferView": nrm_view_idx,
            "byteOffset": 0,
            "componentType": COMPONENT_TYPE_FLOAT,
            "count": part.normals.len(),
            "type": "VEC3",
        }));

        // Write INDICES bytes (UNSIGNED_INT).
        let vertex_count = part.positions.len() as u32;
        let mut idx_bytes = Vec::with_capacity(part.indices.len() * 4);
        for &idx in &part.indices {
            if idx >= vertex_count {
                return Err(format!(
                    "part '{}' index {idx} out of range (vertex count {vertex_count})",
                    part.name
                ));
            }
            idx_bytes.extend_from_slice(&idx.to_le_bytes());
        }
        let (idx_offset, idx_len) = push_bytes(&mut bin, &idx_bytes);
        let idx_view_idx = buffer_views.len();
        buffer_views.push(json!({
            "buffer": 0,
            "byteOffset": idx_offset,
            "byteLength": idx_len,
            "target": TARGET_ELEMENT_ARRAY_BUFFER,
        }));
        let idx_acc_idx = accessors.len();
        accessors.push(json!({
            "bufferView": idx_view_idx,
            "byteOffset": 0,
            "componentType": COMPONENT_TYPE_UNSIGNED_INT,
            "count": part.indices.len(),
            "type": "SCALAR",
        }));

        // Optional opaque PBR material.
        let mut primitive = json!({
            "mode": 4,
            "attributes": {
                "POSITION": pos_acc_idx,
                "NORMAL": nrm_acc_idx,
            },
            "indices": idx_acc_idx,
        });
        if let Some(rgba) = part.base_color {
            let mat_idx = materials.len();
            materials.push(json!({
                "name": format!("{}_material", part.name),
                "alphaMode": "OPAQUE",
                "doubleSided": false,
                "pbrMetallicRoughness": {
                    "baseColorFactor": [rgba[0], rgba[1], rgba[2], 1.0_f32],
                    "metallicFactor": 0.1,
                    "roughnessFactor": 0.7,
                }
            }));
            primitive["material"] = json!(mat_idx);
        }

        let mesh_idx = meshes.len();
        meshes.push(json!({
            "name": part.name,
            "primitives": [primitive],
        }));

        let node_idx = nodes.len();
        let node_name = if part.name.is_empty() {
            format!("part_{part_idx}")
        } else {
            part.name.clone()
        };
        nodes.push(json!({
            "name": node_name,
            "mesh": mesh_idx,
        }));
        scene_nodes.push(node_idx);
    }

    let mut document = json!({
        "asset": {
            "version": "2.0",
            "generator": "animatix convert",
        },
        "scene": 0,
        "scenes": [{ "nodes": scene_nodes }],
        "nodes": nodes,
        "meshes": meshes,
        "accessors": accessors,
        "bufferViews": buffer_views,
        "buffers": [{ "byteLength": bin.len() }],
    });
    if !materials.is_empty() {
        document["materials"] = json!(materials);
    }

    let mut json_bytes = serde_json::to_vec(&document)
        .map_err(|err| format!("failed to serialize GLB JSON chunk: {err}"))?;
    pad_to_4(&mut json_bytes, 0x20);
    pad_to_4(&mut bin, 0x00);

    let total_len = 12usize
        .checked_add(8 + json_bytes.len())
        .and_then(|n| n.checked_add(8 + bin.len()))
        .ok_or("GLB file size overflow")?;
    let total_len_u32 = u32::try_from(total_len).map_err(|_| "GLB file exceeds 4 GiB limit")?;

    let mut out = Vec::with_capacity(total_len);
    out.extend_from_slice(GLB_MAGIC);
    out.extend_from_slice(&GLB_VERSION.to_le_bytes());
    out.extend_from_slice(&total_len_u32.to_le_bytes());

    out.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(&CHUNK_TYPE_JSON.to_le_bytes());
    out.extend_from_slice(&json_bytes);

    out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    out.extend_from_slice(&CHUNK_TYPE_BIN.to_le_bytes());
    out.extend_from_slice(&bin);

    Ok(out)
}
