//! Borrowed bundles of the per-entity property tiers.
//! `World::fields(id)` / `World::fields_mut(id)` are the only constructors,
//! so the storage layout behind a tier can change without touching callers.
//! See `docs/ecs.md` §3 (access layer).

use crate::primitives::{ImagePayload, SvgPayload};
use crate::timeline::actor_caps::ActorCaps;
use crate::timeline::animation_track::{
    GeometryTracks, HighlightTracks, ShapeTracks, StyleTracks, TextTracks,
};
use crate::timeline::plan::PropertyPlan;
use crate::timeline::property_engine::PropertyValue;
use crate::timeline::property_track::PropertyTrack;

use super::{EntityId, World};

/// Immutable view of one entity's property tiers.
pub struct TrackFields<'a> {
    /// Geometry tier (at/position/size/rotation/…).
    pub geometry: Option<&'a GeometryTracks>,
    /// Style tier (color/opacity/stroke/…).
    pub style: Option<&'a StyleTracks>,
    /// Shape tier (shape_type/line_from/…).
    pub shape: Option<&'a ShapeTracks>,
    /// Text tier.
    pub text: Option<&'a TextTracks>,
    /// Equation-fragment highlight tier.
    pub highlight: Option<&'a HighlightTracks>,
    /// Tagged union tracks keyed by property name.
    pub tagged_tracks: Option<&'a super::TaggedTracksComponent>,
    /// Image payload.
    pub image_payload: Option<&'a ImagePayload>,
    /// SVG payload.
    pub svg_payload: Option<&'a SvgPayload>,
    /// Actor label (diagnostics).
    pub label: &'a str,
    /// Capability projection for this entity.
    pub caps: ActorCaps,
    /// Registry-derived property plan for this entity.
    pub property_plan: Option<&'a PropertyPlan>,
}

/// Mutable view of one entity's property tiers.
pub struct TrackFieldsMut<'a> {
    /// Geometry tier.
    pub geometry: Option<&'a mut GeometryTracks>,
    /// Style tier.
    pub style: Option<&'a mut StyleTracks>,
    /// Shape tier.
    pub shape: Option<&'a mut ShapeTracks>,
    /// Text tier.
    pub text: Option<&'a mut TextTracks>,
    /// Highlight tier.
    pub highlight: Option<&'a mut HighlightTracks>,
    /// Tagged union tracks.
    pub tagged_tracks: Option<&'a mut super::TaggedTracksComponent>,
    /// Image payload.
    pub image_payload: Option<&'a mut ImagePayload>,
    /// Actor label (diagnostics).
    pub label: &'a str,
    /// Capability projection for this entity.
    pub caps: ActorCaps,
    /// Registry-derived property plan for this entity.
    pub property_plan: Option<&'a mut PropertyPlan>,
}

impl World {
    /// Assemble the immutable tier bundle for `id`, when the entity exists.
    pub fn fields(&self, id: EntityId) -> Option<TrackFields<'_>> {
        if !self.tracks.exists(id) {
            return None;
        }
        Some(TrackFields {
            geometry: self.geometry.try_get(id),
            style: self.style.try_get(id),
            shape: self.shape.get(id),
            text: self.text.get(id),
            highlight: self.highlight.get(id),
            tagged_tracks: self.tagged_tracks.try_get(id),
            image_payload: self.image_payload.get(id),
            svg_payload: self.svg_payload.get(id),
            label: self.label(id).unwrap_or(""),
            caps: self.caps(id),
            property_plan: self.property_plan.try_get(id),
        })
    }

    /// Assemble the mutable tier bundle for `id`, when the entity exists.
    pub fn fields_mut(&mut self, id: EntityId) -> Option<TrackFieldsMut<'_>> {
        if !self.tracks.exists(id) {
            return None;
        }
        let label = self.tracks.get_label(id).unwrap_or("");
        let caps = self.caps(id);
        Some(TrackFieldsMut {
            geometry: self.geometry.try_get_mut(id),
            style: self.style.try_get_mut(id),
            shape: self.shape.get_mut(id),
            text: self.text.get_mut(id),
            highlight: self.highlight.get_mut(id),
            tagged_tracks: self.tagged_tracks.try_get_mut(id),
            image_payload: self.image_payload.get_mut(id),
            label,
            caps,
            property_plan: self.property_plan.try_get_mut(id),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timeline::Timeline;

    #[test]
    fn fields_expose_the_entity_tiers() {
        let mut timeline = Timeline::new();
        let id = timeline.world_mut().spawn("box", "Rect");
        timeline.world_mut().style_mut(id).opacity = Some(PropertyTrack::new(0.5));

        let fields = timeline.world().fields(id).expect("entity fields");
        assert_eq!(fields.style.expect("style tier").opacity.as_ref().unwrap().default_value, 0.5);
        assert!(timeline.world().fields(EntityId(999)).is_none());
    }

    #[test]
    fn mutable_fields_write_through_to_the_track() {
        let mut timeline = Timeline::new();
        let id = timeline.world_mut().spawn("box", "Rect");

        {
            let mut fields = timeline.world_mut().fields_mut(id).expect("entity fields");
            fields.style.as_mut().expect("style tier").opacity = Some(PropertyTrack::new(0.25));
            fields.geometry.as_mut().expect("geometry tier").size =
                Some(PropertyTrack::new([10.0, 20.0]));
        }

        assert_eq!(timeline.world().style(id).opacity.as_ref().unwrap().default_value, 0.25);
        assert_eq!(
            timeline.world().geometry(id).size.as_ref().unwrap().default_value,
            [10.0, 20.0]
        );
    }
}

impl<'a> TrackFields<'a> {
    /// Immutable reference to one registry-backed property field.
    pub fn field_ref(
        &self,
        field: crate::timeline::property_registry::ActorField,
    ) -> Option<crate::timeline::dispatch::TrackFieldRef<'a>> {
        use crate::timeline::dispatch::TrackFieldRef;
        use crate::timeline::property_registry::ActorField::*;
        Some(match field {
            Position => TrackFieldRef::Vec2(self.geometry?.position.as_ref()),
            MotionOffset => TrackFieldRef::Vec2(self.geometry?.motion_offset.as_deref()),
            Size => TrackFieldRef::Vec2(self.geometry?.size.as_ref()),
            LayoutSize => TrackFieldRef::Vec2(self.geometry?.layout_size.as_ref()),
            Rotation => TrackFieldRef::F32(self.geometry?.rotation.as_ref()),
            Scale => TrackFieldRef::F32(self.geometry?.scale.as_ref()),
            Transform => TrackFieldRef::Transform(self.geometry?.transform.as_deref()),
            Color => TrackFieldRef::Vec4(self.style?.color.as_ref()),
            Opacity => TrackFieldRef::F32(self.style?.opacity.as_ref()),
            StrokeWidth => TrackFieldRef::F32(self.style?.stroke_width.as_ref()),
            StrokeColor => TrackFieldRef::Vec4(self.style?.stroke_color.as_ref()),
            HiddenStrokeColor => TrackFieldRef::Vec4(self.style?.hidden_stroke.as_deref()),
            StrokeProgress => TrackFieldRef::F32(self.style?.stroke_progress.as_deref()),
            FillOpacity => TrackFieldRef::F32(self.style?.fill_opacity.as_deref()),
            ShapeType => TrackFieldRef::ShapeType(self.shape?.shape_type.as_ref()),
            LineFrom => TrackFieldRef::Vec2(self.shape?.line_from.as_ref()),
            LineTo => TrackFieldRef::Vec2(self.shape?.line_to.as_ref()),
            HeadSize => TrackFieldRef::F32(self.shape?.head_size.as_ref()),
            LineCap => TrackFieldRef::U32(self.style?.line_cap.as_deref()),
            LineJoin => TrackFieldRef::U32(self.style?.line_join.as_deref()),
            ArcAngles => TrackFieldRef::Vec2(self.shape?.arc_angles.as_ref()),
            CornerRadius => TrackFieldRef::F32(self.shape?.corner_radius.as_ref()),
            Points => TrackFieldRef::PointList(self.shape?.points.as_ref()),
            DashPattern => TrackFieldRef::F32List(self.style?.dash_pattern.as_deref()),
            FillGradient => TrackFieldRef::Gradient(self.style?.fill_gradient.as_deref()),
            StrokeGradient => TrackFieldRef::Gradient(self.style?.stroke_gradient.as_deref()),
            GradientExtend => TrackFieldRef::String(self.style?.gradient_extend.as_deref()),
            GradientSpace => TrackFieldRef::String(self.style?.gradient_space.as_deref()),
            DashOffset => TrackFieldRef::F32(self.style?.dash_offset.as_deref()),
            Blend => TrackFieldRef::String(self.style?.blend.as_deref()),
            Commands => TrackFieldRef::CommandList(self.shape?.commands.as_ref()),
            TextContent => TrackFieldRef::String(self.text?.text_content.as_ref()),
            TextMaxWidth => TrackFieldRef::F32(self.text?.text_max_width.as_deref()),
            TextAlign => TrackFieldRef::String(self.text?.text_align.as_deref()),
            TextAnchor => TrackFieldRef::String(self.text?.text_anchor.as_deref()),
            Overflow => TrackFieldRef::String(self.text?.overflow.as_deref()),
            Language => TrackFieldRef::String(self.text?.language.as_deref()),
            FontFamily => TrackFieldRef::String(self.text?.font_family.as_ref()),
            FontSize => TrackFieldRef::F32(self.text?.font_size.as_ref()),
            CharProgress => TrackFieldRef::F32(self.text?.char_progress.as_deref()),
            PlacementMode => TrackFieldRef::PlacementMode(self.geometry?.placement_mode.as_deref()),
            MorphOptions => TrackFieldRef::MorphOptions(self.style?.morph_options.as_deref()),
            Ascent => TrackFieldRef::F32(self.text?.ascent.as_deref()),
            Descent => TrackFieldRef::F32(self.text?.descent.as_deref()),
            Baseline => TrackFieldRef::F32(self.text?.baseline.as_deref()),
            HighlightColor => TrackFieldRef::Vec4(self.highlight?.highlight_color.as_ref()),
            HighlightOpacity => TrackFieldRef::F32(self.highlight?.highlight_opacity.as_ref()),
            HighlightPadding => TrackFieldRef::F32(self.highlight?.highlight_padding.as_ref()),
            HighlightRadius => TrackFieldRef::F32(self.highlight?.highlight_radius.as_ref()),
            FontWeight => TrackFieldRef::F32(self.text?.font_weight.as_deref()),
            FontStyle => TrackFieldRef::String(self.text?.font_style.as_deref()),
            LineHeight => TrackFieldRef::F32(self.text?.line_height.as_deref()),
            LetterSpacing => TrackFieldRef::F32(self.text?.letter_spacing.as_deref()),
            WordSpacing => TrackFieldRef::F32(self.text?.word_spacing.as_deref()),
            MinWidth => TrackFieldRef::F32(self.geometry?.min_width.as_deref()),
            MinHeight => TrackFieldRef::F32(self.geometry?.min_height.as_deref()),
            MaxItemWidth => TrackFieldRef::F32(self.geometry?.max_item_width.as_deref()),
            MaxHeight => TrackFieldRef::F32(self.geometry?.max_height.as_deref()),
            LabelAt => TrackFieldRef::Vec2(self.geometry?.label_at.as_deref()),
            CalloutTarget => TrackFieldRef::String(self.geometry?.callout_target.as_deref()),
            CalloutPlace => TrackFieldRef::CalloutPlace(self.geometry?.callout_place.as_deref()),
            CalloutStandoff => TrackFieldRef::F32(self.geometry?.callout_standoff.as_deref()),
            CalloutToOffset => TrackFieldRef::Vec2(self.geometry?.callout_to_offset.as_deref()),
            VectorPaths => TrackFieldRef::VectorPaths(self.shape?.vector_paths.as_ref()),
            TextPaths => TrackFieldRef::TextPaths(self.text?.text_paths.as_ref()),
            ImageData => return self.image_payload.map(|p| TrackFieldRef::Image(p.image.as_ref())),
            PositionBinding => {
                TrackFieldRef::PositionBinding(self.geometry?.position_binding.as_deref())
            },
            Tagged(name) => {
                return self
                    .tagged_tracks?
                    .get(name)
                    .map(|slot| TrackFieldRef::Tagged(name, slot.as_ref()));
            },
            AudioVolume => TrackFieldRef::F32(self.geometry?.volume.as_deref()),
            SvgPaths | AudioSource | PositionBindingGroup | VectorShapeGroup | PlotDomainGroup
            | ContainerLayoutGroup | NoStorage => return None,
        })
    }
}

impl<'a> TrackFieldsMut<'a> {
    /// Mutable reference to one registry-backed property field.
    pub fn field_mut(
        &mut self,
        field: crate::timeline::property_registry::ActorField,
    ) -> Option<crate::timeline::dispatch::TrackFieldMut<'_>> {
        use crate::timeline::dispatch::TrackFieldMut;
        use crate::timeline::property_registry::ActorField;
        use crate::timeline::property_track::TrackSlotMut;
        if let ActorField::Tagged(name) = field {
            let tracks = self.tagged_tracks.as_mut()?;
            return Some(TrackFieldMut::Tagged(
                name,
                TrackSlotMut::Inline(tracks.entry(name.to_string()).or_default()),
            ));
        }
        use ActorField::*;
        Some(match field {
            Position => {
                TrackFieldMut::Vec2(TrackSlotMut::Inline(&mut self.geometry.as_mut()?.position))
            },
            MotionOffset => {
                TrackFieldMut::Vec2(TrackSlotMut::Boxed(&mut self.geometry.as_mut()?.motion_offset))
            },
            Size => TrackFieldMut::Vec2(TrackSlotMut::Inline(&mut self.geometry.as_mut()?.size)),
            LayoutSize => {
                TrackFieldMut::Vec2(TrackSlotMut::Inline(&mut self.geometry.as_mut()?.layout_size))
            },
            Rotation => {
                TrackFieldMut::F32(TrackSlotMut::Inline(&mut self.geometry.as_mut()?.rotation))
            },
            Scale => TrackFieldMut::F32(TrackSlotMut::Inline(&mut self.geometry.as_mut()?.scale)),
            Transform => TrackFieldMut::Transform(TrackSlotMut::Boxed(
                &mut self.geometry.as_mut()?.transform,
            )),
            Color => TrackFieldMut::Vec4(TrackSlotMut::Inline(&mut self.style.as_mut()?.color)),
            _ => return self.style_shape_text_field_mut(field),
        })
    }

    fn style_shape_text_field_mut(
        &mut self,
        field: crate::timeline::property_registry::ActorField,
    ) -> Option<crate::timeline::dispatch::TrackFieldMut<'_>> {
        use crate::timeline::dispatch::TrackFieldMut;
        use crate::timeline::property_registry::ActorField::{self, *};
        use crate::timeline::property_track::TrackSlotMut;
        Some(match field {
            Opacity => TrackFieldMut::F32(TrackSlotMut::Inline(&mut self.style.as_mut()?.opacity)),
            StrokeWidth => {
                TrackFieldMut::F32(TrackSlotMut::Inline(&mut self.style.as_mut()?.stroke_width))
            },
            StrokeColor => {
                TrackFieldMut::Vec4(TrackSlotMut::Inline(&mut self.style.as_mut()?.stroke_color))
            },
            HiddenStrokeColor => {
                TrackFieldMut::Vec4(TrackSlotMut::Boxed(&mut self.style.as_mut()?.hidden_stroke))
            },
            StrokeProgress => {
                TrackFieldMut::F32(TrackSlotMut::Boxed(&mut self.style.as_mut()?.stroke_progress))
            },
            FillOpacity => {
                TrackFieldMut::F32(TrackSlotMut::Boxed(&mut self.style.as_mut()?.fill_opacity))
            },
            ShapeType => {
                TrackFieldMut::ShapeType(TrackSlotMut::Inline(&mut self.shape.as_mut()?.shape_type))
            },
            LineFrom => {
                TrackFieldMut::Vec2(TrackSlotMut::Inline(&mut self.shape.as_mut()?.line_from))
            },
            LineTo => TrackFieldMut::Vec2(TrackSlotMut::Inline(&mut self.shape.as_mut()?.line_to)),
            HeadSize => {
                TrackFieldMut::F32(TrackSlotMut::Inline(&mut self.shape.as_mut()?.head_size))
            },
            LineCap => TrackFieldMut::U32(TrackSlotMut::Boxed(&mut self.style.as_mut()?.line_cap)),
            LineJoin => {
                TrackFieldMut::U32(TrackSlotMut::Boxed(&mut self.style.as_mut()?.line_join))
            },
            ArcAngles => {
                TrackFieldMut::Vec2(TrackSlotMut::Inline(&mut self.shape.as_mut()?.arc_angles))
            },
            CornerRadius => {
                TrackFieldMut::F32(TrackSlotMut::Inline(&mut self.shape.as_mut()?.corner_radius))
            },
            Points => {
                TrackFieldMut::PointList(TrackSlotMut::Inline(&mut self.shape.as_mut()?.points))
            },
            DashPattern => {
                TrackFieldMut::F32List(TrackSlotMut::Boxed(&mut self.style.as_mut()?.dash_pattern))
            },
            FillGradient => TrackFieldMut::Gradient(TrackSlotMut::Boxed(
                &mut self.style.as_mut()?.fill_gradient,
            )),
            StrokeGradient => TrackFieldMut::Gradient(TrackSlotMut::Boxed(
                &mut self.style.as_mut()?.stroke_gradient,
            )),
            GradientExtend => TrackFieldMut::String(TrackSlotMut::Boxed(
                &mut self.style.as_mut()?.gradient_extend,
            )),
            GradientSpace => {
                TrackFieldMut::String(TrackSlotMut::Boxed(&mut self.style.as_mut()?.gradient_space))
            },
            DashOffset => {
                TrackFieldMut::F32(TrackSlotMut::Boxed(&mut self.style.as_mut()?.dash_offset))
            },
            Blend => TrackFieldMut::String(TrackSlotMut::Boxed(&mut self.style.as_mut()?.blend)),
            Commands => {
                TrackFieldMut::CommandList(TrackSlotMut::Inline(&mut self.shape.as_mut()?.commands))
            },
            TextContent => {
                TrackFieldMut::String(TrackSlotMut::Inline(&mut self.text.as_mut()?.text_content))
            },
            TextMaxWidth => {
                TrackFieldMut::F32(TrackSlotMut::Boxed(&mut self.text.as_mut()?.text_max_width))
            },
            TextAlign => {
                TrackFieldMut::String(TrackSlotMut::Boxed(&mut self.text.as_mut()?.text_align))
            },
            TextAnchor => {
                TrackFieldMut::String(TrackSlotMut::Boxed(&mut self.text.as_mut()?.text_anchor))
            },
            Overflow => {
                TrackFieldMut::String(TrackSlotMut::Boxed(&mut self.text.as_mut()?.overflow))
            },
            Language => {
                TrackFieldMut::String(TrackSlotMut::Boxed(&mut self.text.as_mut()?.language))
            },
            FontFamily => {
                TrackFieldMut::String(TrackSlotMut::Inline(&mut self.text.as_mut()?.font_family))
            },
            FontSize => {
                TrackFieldMut::F32(TrackSlotMut::Inline(&mut self.text.as_mut()?.font_size))
            },
            CharProgress => {
                TrackFieldMut::F32(TrackSlotMut::Boxed(&mut self.text.as_mut()?.char_progress))
            },
            PlacementMode => TrackFieldMut::PlacementMode(TrackSlotMut::Boxed(
                &mut self.geometry.as_mut()?.placement_mode,
            )),
            MorphOptions => TrackFieldMut::MorphOptions(TrackSlotMut::Boxed(
                &mut self.style.as_mut()?.morph_options,
            )),
            Ascent => TrackFieldMut::F32(TrackSlotMut::Boxed(&mut self.text.as_mut()?.ascent)),
            Descent => TrackFieldMut::F32(TrackSlotMut::Boxed(&mut self.text.as_mut()?.descent)),
            Baseline => TrackFieldMut::F32(TrackSlotMut::Boxed(&mut self.text.as_mut()?.baseline)),
            HighlightColor => TrackFieldMut::Vec4(TrackSlotMut::Inline(
                &mut self.highlight.as_mut()?.highlight_color,
            )),
            HighlightOpacity => TrackFieldMut::F32(TrackSlotMut::Inline(
                &mut self.highlight.as_mut()?.highlight_opacity,
            )),
            HighlightPadding => TrackFieldMut::F32(TrackSlotMut::Inline(
                &mut self.highlight.as_mut()?.highlight_padding,
            )),
            HighlightRadius => TrackFieldMut::F32(TrackSlotMut::Inline(
                &mut self.highlight.as_mut()?.highlight_radius,
            )),
            FontWeight => {
                TrackFieldMut::F32(TrackSlotMut::Boxed(&mut self.text.as_mut()?.font_weight))
            },
            FontStyle => {
                TrackFieldMut::String(TrackSlotMut::Boxed(&mut self.text.as_mut()?.font_style))
            },
            LineHeight => {
                TrackFieldMut::F32(TrackSlotMut::Boxed(&mut self.text.as_mut()?.line_height))
            },
            LetterSpacing => {
                TrackFieldMut::F32(TrackSlotMut::Boxed(&mut self.text.as_mut()?.letter_spacing))
            },
            WordSpacing => {
                TrackFieldMut::F32(TrackSlotMut::Boxed(&mut self.text.as_mut()?.word_spacing))
            },
            MinWidth => {
                TrackFieldMut::F32(TrackSlotMut::Boxed(&mut self.geometry.as_mut()?.min_width))
            },
            MinHeight => {
                TrackFieldMut::F32(TrackSlotMut::Boxed(&mut self.geometry.as_mut()?.min_height))
            },
            MaxItemWidth => {
                TrackFieldMut::F32(TrackSlotMut::Boxed(&mut self.geometry.as_mut()?.max_item_width))
            },
            MaxHeight => {
                TrackFieldMut::F32(TrackSlotMut::Boxed(&mut self.geometry.as_mut()?.max_height))
            },
            LabelAt => {
                TrackFieldMut::Vec2(TrackSlotMut::Boxed(&mut self.geometry.as_mut()?.label_at))
            },
            CalloutTarget => TrackFieldMut::String(TrackSlotMut::Boxed(
                &mut self.geometry.as_mut()?.callout_target,
            )),
            CalloutPlace => TrackFieldMut::CalloutPlace(TrackSlotMut::Boxed(
                &mut self.geometry.as_mut()?.callout_place,
            )),
            CalloutStandoff => TrackFieldMut::F32(TrackSlotMut::Boxed(
                &mut self.geometry.as_mut()?.callout_standoff,
            )),
            CalloutToOffset => TrackFieldMut::Vec2(TrackSlotMut::Boxed(
                &mut self.geometry.as_mut()?.callout_to_offset,
            )),
            VectorPaths => TrackFieldMut::VectorPaths(TrackSlotMut::Inline(
                &mut self.shape.as_mut()?.vector_paths,
            )),
            TextPaths => {
                TrackFieldMut::TextPaths(TrackSlotMut::Inline(&mut self.text.as_mut()?.text_paths))
            },
            ImageData => {
                let payload = self.image_payload.as_mut()?;
                TrackFieldMut::Image(TrackSlotMut::Inline(&mut payload.image))
            },
            PositionBinding => TrackFieldMut::PositionBinding(TrackSlotMut::Boxed(
                &mut self.geometry.as_mut()?.position_binding,
            )),
            AudioVolume => {
                TrackFieldMut::F32(TrackSlotMut::Boxed(&mut self.geometry.as_mut()?.volume))
            },
            SvgPaths | AudioSource | PositionBindingGroup | VectorShapeGroup | PlotDomainGroup
            | ContainerLayoutGroup | NoStorage => return None,
            Position
            | MotionOffset
            | Size
            | LayoutSize
            | Rotation
            | Scale
            | Transform
            | Color
            | ActorField::Tagged(_) => unreachable!(),
        })
    }
}

#[cfg(test)]
mod field_access_tests {
    use crate::timeline::Timeline;
    use crate::timeline::dispatch::{TrackFieldMut, TrackFieldRef};
    use crate::timeline::property_registry::ActorField;
    use crate::timeline::property_track::PropertyTrack;

    #[test]
    fn bundle_field_ref_matches_the_track_shape() {
        let mut timeline = Timeline::new();
        let id = timeline.world_mut().spawn("box", "Rect");
        let fields = timeline.world().fields(id).expect("entity fields");
        assert!(matches!(fields.field_ref(ActorField::Opacity), Some(TrackFieldRef::F32(_))));
        assert!(matches!(fields.field_ref(ActorField::Size), Some(TrackFieldRef::Vec2(_))));
        assert!(fields.field_ref(ActorField::NoStorage).is_none());
    }

    #[test]
    fn bundle_field_mut_writes_through() {
        let mut timeline = Timeline::new();
        let id = timeline.world_mut().spawn("box", "Rect");
        timeline
            .world_mut()
            .fields_mut(id)
            .expect("entity fields")
            .field_mut(ActorField::Opacity)
            .and_then(|field| match field {
                TrackFieldMut::F32(mut slot) => {
                    slot.insert(PropertyTrack::new(0.5));
                    Some(())
                },
                _ => None,
            })
            .expect("opacity field");
        assert_eq!(timeline.world().style(id).opacity.as_ref().unwrap().default_value, 0.5);
    }
}

impl<'a> TrackFields<'a> {
    /// Read one property value at `time_ms`, preferring the registry plan for
    /// tagged fields and falling back to the tier track.
    pub fn read_property_value(
        &self,
        field: crate::timeline::property_registry::ActorField,
        time_ms: u64,
    ) -> Option<PropertyValue> {
        use crate::timeline::property_registry::ActorField;
        if let ActorField::Tagged(name) = field {
            let plan_empty = self.property_plan.is_none_or(|p| p.is_empty());
            let tagged_empty = self.tagged_tracks.is_none_or(|t| t.is_empty());
            if plan_empty && tagged_empty {
                return None;
            }
            if !plan_empty
                && name != "legend"
                && name != "callout_place"
                && let Some(id) = crate::timeline::property_registry::property_id(name)
                && let Some(slot) = self.property_plan?.get(id)
                && let Some(value) = slot.track.sample(time_ms)
            {
                return Some(value);
            }
            if tagged_empty {
                return None;
            }
        }
        self.field_ref(field).and_then(|f| f.evaluate_value(time_ms))
    }
}

impl World {
    /// Read one property value for an entity at `time_ms`.
    pub fn read_property_value(
        &self,
        id: EntityId,
        field: crate::timeline::property_registry::ActorField,
        time_ms: u64,
    ) -> Option<PropertyValue> {
        if let crate::timeline::property_registry::ActorField::Tagged(_) = field
            && self.property_plan.get(id).is_empty()
            && self.tagged_tracks.try_get(id).is_none_or(|t| t.is_empty())
        {
            return None;
        }
        self.fields(id)?.read_property_value(field, time_ms)
    }
}

#[cfg(test)]
mod read_tests {
    use crate::timeline::Timeline;
    use crate::timeline::property_registry::ActorField;
    use crate::timeline::property_track::PropertyTrack;

    #[test]
    fn world_read_property_value_matches_the_track() {
        let mut timeline = Timeline::new();
        let id = timeline.world_mut().spawn("box", "Rect");
        let mut track = PropertyTrack::new(0.25_f32);
        track.add_keyframe(0, 0.25, crate::easing::Easing::Linear);
        track.add_keyframe(100, 0.75, crate::easing::Easing::Linear);
        timeline.world_mut().style_mut(id).opacity = Some(track);

        assert_eq!(
            timeline.world().read_property_value(id, ActorField::Opacity, 0),
            Some(crate::timeline::PropertyValue::F32(0.25))
        );
        assert_eq!(
            timeline.world().read_property_value(id, ActorField::Opacity, 100),
            Some(crate::timeline::PropertyValue::F32(0.75))
        );
    }
}

impl World {
    /// Write one property value for an entity, routing through the tier bundle.
    pub fn write_property_field(
        &mut self,
        id: EntityId,
        field: crate::timeline::property_registry::ActorField,
        value: PropertyValue,
        t_start_ms: u64,
        t_end_ms: u64,
        easing: crate::easing::Easing,
        diagnostics: &mut Vec<crate::diagnostics::Diagnostic>,
    ) {
        if let Some(mut fields) = self.fields_mut(id) {
            crate::timeline::property_engine::write_property_fields(
                &mut fields,
                field,
                value,
                t_start_ms,
                t_end_ms,
                easing,
                diagnostics,
            );
        }
    }
}

#[cfg(test)]
mod write_tests {
    use crate::timeline::Timeline;
    use crate::timeline::property_registry::ActorField;

    #[test]
    fn world_write_property_field_writes_through() {
        let mut timeline = Timeline::new();
        let id = timeline.world_mut().spawn("box", "Rect");
        let mut diagnostics = Vec::new();
        timeline.world_mut().write_property_field(
            id,
            ActorField::Opacity,
            crate::timeline::PropertyValue::F32(0.6),
            0,
            100,
            crate::easing::Easing::Linear,
            &mut diagnostics,
        );
        assert!(diagnostics.is_empty());
        let style = timeline.world().style(id);
        assert_eq!(style.opacity.as_ref().unwrap().evaluate(100), 0.6);
    }
}

impl<'a> TrackFields<'a> {
    fn svg_paths_track_for(
        &self,
        field: crate::timeline::property_registry::ActorField,
    ) -> Option<&'a PropertyTrack<Option<Vec<crate::timeline::VelloPath>>>> {
        if self.caps.vector_paths
            && field == crate::timeline::property_registry::ActorField::ImageData
        {
            self.svg_payload.and_then(|p| p.svg_paths_track.as_ref())
        } else {
            None
        }
    }

    /// Whether the property has any keyframes.
    pub fn property_has_keyframes(
        &self,
        field: crate::timeline::property_registry::ActorField,
    ) -> bool {
        self.property_keyframe_count(field) > 0
    }

    /// Whether the property has a keyframe at exactly `time_ms`.
    pub fn property_has_keyframe_at(
        &self,
        field: crate::timeline::property_registry::ActorField,
        time_ms: u64,
    ) -> bool {
        if let Some(svg) = self.svg_paths_track_for(field) {
            return svg.keyframes.contains_key(&time_ms);
        }
        if let Some(id) = plan_id_for_field(&field)
            && self.property_plan.is_some_and(|plan| plan.has_keyframe_at(id, time_ms))
        {
            return true;
        }
        self.field_ref(field).is_some_and(|f| f.has_keyframe_at(time_ms))
    }

    /// Number of keyframes on the property.
    pub fn property_keyframe_count(
        &self,
        field: crate::timeline::property_registry::ActorField,
    ) -> usize {
        if let Some(svg) = self.svg_paths_track_for(field) {
            return svg.keyframes.len();
        }
        if let Some(id) = plan_id_for_field(&field) {
            let count = self.property_plan.map_or(0, |plan| plan.keyframe_count(id));
            if count > 0 {
                return count;
            }
        }
        self.field_ref(field).map_or(0, |f| f.keyframe_count())
    }

    /// Sorted keyframe times on the property.
    pub fn property_keyframe_times(
        &self,
        field: crate::timeline::property_registry::ActorField,
    ) -> Vec<u64> {
        if let Some(svg) = self.svg_paths_track_for(field) {
            let mut times: Vec<u64> = svg.keyframes.keys().copied().collect();
            times.sort_unstable();
            return times;
        }
        if let Some(id) = plan_id_for_field(&field) {
            let times = self.property_plan.map_or(Vec::new(), |plan| plan.keyframe_times(id));
            if !times.is_empty() {
                return times;
            }
        }
        self.field_ref(field).map_or(Vec::new(), |f| f.keyframe_times())
    }

    /// Easing at one keyframe.
    pub fn property_keyframe_easing(
        &self,
        field: crate::timeline::property_registry::ActorField,
        time_ms: u64,
    ) -> Option<crate::easing::Easing> {
        if let Some(svg) = self.svg_paths_track_for(field) {
            return svg.keyframes.get(&time_ms).map(|(_, easing)| *easing);
        }
        if let Some(id) = plan_id_for_field(&field)
            && let Some(easing) =
                self.property_plan.and_then(|plan| plan.keyframe_easing(id, time_ms))
        {
            return Some(easing);
        }
        self.field_ref(field).and_then(|f| f.keyframe_easing(time_ms))
    }
}

fn plan_id_for_field(
    field: &crate::timeline::property_registry::ActorField,
) -> Option<animatix_syntax::schema::PropertyId> {
    match field {
        crate::timeline::property_registry::ActorField::Tagged(name)
            if *name != "legend" && *name != "callout_place" =>
        {
            crate::timeline::property_registry::property_id(name)
        },
        _ => None,
    }
}

impl World {
    /// Whether one property has any keyframes for an entity.
    pub fn property_has_keyframes(
        &self,
        id: EntityId,
        field: crate::timeline::property_registry::ActorField,
    ) -> bool {
        self.fields(id).is_some_and(|f| f.property_has_keyframes(field))
    }

    /// Easing at one property keyframe.
    pub fn property_keyframe_easing(
        &self,
        id: EntityId,
        field: crate::timeline::property_registry::ActorField,
        time_ms: u64,
    ) -> Option<crate::easing::Easing> {
        self.fields(id).and_then(|f| f.property_keyframe_easing(field, time_ms))
    }

    /// Whether one property has a keyframe at exactly `time_ms`.
    pub fn property_has_keyframe_at(
        &self,
        id: EntityId,
        field: crate::timeline::property_registry::ActorField,
        time_ms: u64,
    ) -> bool {
        self.fields(id).is_some_and(|f| f.property_has_keyframe_at(field, time_ms))
    }

    /// Number of keyframes on one property for an entity.
    pub fn property_keyframe_count(
        &self,
        id: EntityId,
        field: crate::timeline::property_registry::ActorField,
    ) -> usize {
        self.fields(id).map_or(0, |f| f.property_keyframe_count(field))
    }

    /// Sorted keyframe times on one property for an entity.
    pub fn property_keyframe_times(
        &self,
        id: EntityId,
        field: crate::timeline::property_registry::ActorField,
    ) -> Vec<u64> {
        self.fields(id).map_or(Vec::new(), |f| f.property_keyframe_times(field))
    }
}

#[cfg(test)]
mod keyframe_tests {
    use crate::easing::Easing;
    use crate::timeline::Timeline;
    use crate::timeline::property_registry::ActorField;
    use crate::timeline::property_track::PropertyTrack;

    #[test]
    fn world_keyframe_introspection_matches_the_track() {
        let mut timeline = Timeline::new();
        let id = timeline.world_mut().spawn("box", "Rect");
        let mut track = PropertyTrack::new(0.0_f32);
        track.add_keyframe(0, 0.0, Easing::Linear);
        track.add_keyframe(100, 1.0, Easing::Linear);
        timeline.world_mut().style_mut(id).opacity = Some(track);

        assert!(timeline.world().property_has_keyframes(id, ActorField::Opacity));
        assert_eq!(timeline.world().property_keyframe_count(id, ActorField::Opacity), 2);
        assert_eq!(timeline.world().property_keyframe_times(id, ActorField::Opacity), vec![0, 100]);
    }
}

#[cfg(test)]
mod tagged_field_tests {
    use crate::timeline::Timeline;
    use crate::timeline::dispatch::{TrackFieldMut, TrackFieldRef};
    use crate::timeline::property_registry::ActorField;

    #[test]
    fn tagged_fields_use_the_tagged_store() {
        let mut timeline = Timeline::new();
        let id = timeline.world_mut().spawn("legend", "Rect");
        {
            let mut fields = timeline.world_mut().fields_mut(id).expect("entity");
            match fields.field_mut(ActorField::Tagged("legend")) {
                Some(TrackFieldMut::Tagged(name, mut slot)) => {
                    assert_eq!(name, "legend");
                    slot.insert(crate::timeline::PropertyTrack::new(
                        crate::timeline::PropertyValue::Bool(true),
                    ));
                },
                _ => panic!("expected a tagged field"),
            }
        }

        let fields = timeline.world().fields(id).expect("entity");
        assert!(matches!(
            fields.field_ref(ActorField::Tagged("legend")),
            Some(TrackFieldRef::Tagged("legend", _))
        ));
    }
}

impl World {
    /// Whether a registry field is currently interpolating at `time_ms`.
    pub fn is_field_currently_animating(
        &self,
        id: EntityId,
        field: crate::timeline::property_registry::ActorField,
        time_ms: u64,
    ) -> bool {
        self.fields(id)
            .and_then(|fields| fields.field_ref(field))
            .is_some_and(|field| field.is_currently_animating(time_ms))
    }

    /// Whether two or more distinct keyframe values make `property` animated.
    pub fn is_property_animated(&self, id: EntityId, property: &str) -> bool {
        let Some(schema) = crate::timeline::property_registry::lookup_property(property) else {
            return false;
        };
        let field = schema.field_for_actor(&self.caps(id), self.actor_type(id));
        if let Some(g) = &self.geometry(id).projection
            && let Some(times) = g.times(property)
        {
            return times.split_first().is_some_and(|(t, rest)| {
                let first = g.read(property, *t);
                rest.iter().any(|t| g.read(property, *t) != first)
            });
        }
        let times = self.property_keyframe_times(id, field);
        if times.len() < 2 {
            return false;
        }
        let Some(first) = self.read_property_value(id, field, times[0]) else {
            return true;
        };
        times[1..]
            .iter()
            .any(|&time| self.read_property_value(id, field, time) != Some(first.clone()))
    }
}
