use super::*;

#[test]
fn draw_command_stays_compact() {
    assert!(
        std::mem::size_of::<Draw>() <= 128,
        "Draw grew to {} bytes (budget <= 128)",
        std::mem::size_of::<Draw>()
    );
}

#[test]
fn scene_clone_shares_backing_until_mutated() {
    let mut scene = Scene::new();
    scene.fill(
        Fill::NonZero,
        Affine::IDENTITY,
        Color::WHITE,
        None,
        &Rect::new(0.0, 0.0, 10.0, 10.0),
    );
    let cloned = scene.clone();
    assert!(Arc::ptr_eq(&scene.draws, &cloned.draws));

    scene.reset();
    assert!(scene.draws().is_empty());
    assert_eq!(cloned.draws().len(), 1);
}

#[test]
fn rounded_rect_paints_the_same_contour_in_fill_then_stroke_order() {
    let transform = Affine::translate((12.0, 30.0));
    let style = Stroke::new(2.0).with_join(kurbo::Join::Miter);
    for radius in [0.0, 8.0, 500.0] {
        let shape = RoundedRect::new(0.0, 0.0, 1024.0, 1024.0, radius);
        let expected = shape_to_path(&shape);
        let mut scene = Scene::new();
        scene.draw_rounded_rect(&shape, transform, None, None);
        assert!(scene.draws().is_empty());

        scene.draw_rounded_rect(&shape, transform, Some(Color::WHITE), None);
        assert!(matches!(scene.draws(), [Draw::Fill { path, .. }] if **path == expected));
        scene.reset();

        scene.draw_rounded_rect(&shape, transform, None, Some((style.clone(), Color::BLACK)));
        assert!(matches!(scene.draws(), [Draw::Stroke { path, .. }] if **path == expected));
        scene.reset();

        scene.draw_rounded_rect(
            &shape,
            transform,
            Some(Color::WHITE),
            Some((style.clone(), Color::BLACK)),
        );
        let [
            Draw::Fill {
                path: fill_path,
                transform: fill_transform,
                ..
            },
            Draw::Stroke {
                path: stroke_path,
                transform: stroke_transform,
                style: drawn_style,
                ..
            },
        ] = scene.draws()
        else {
            panic!("expected fill before stroke");
        };
        assert!(Arc::ptr_eq(fill_path, stroke_path));
        assert_eq!(**fill_path, expected);
        assert_eq!(*fill_transform, transform);
        assert_eq!(*stroke_transform, transform);
        assert_eq!(drawn_style.to_kurbo(), style);
    }
}

#[test]
fn scene_keeps_draw_order_and_reuses_capacity_after_reset() {
    let mut scene = Scene::new();
    let path = Rect::new(0.0, 0.0, 4.0, 5.0).into_path(0.1);
    scene.fill(Fill::NonZero, Affine::IDENTITY, Color::WHITE, None, &path);
    scene.push_clip(Fill::EvenOdd, Affine::translate((2.0, 3.0)), &path);
    scene.pop_layer();

    assert!(matches!(scene.draws()[0], Draw::Fill { .. }));
    assert!(matches!(
        scene.draws()[1],
        Draw::Push {
            fill: Fill::EvenOdd,
            ..
        }
    ));
    assert!(matches!(scene.draws()[2], Draw::Pop));
    let capacity = scene.draws.capacity();
    scene.reset();
    assert!(scene.draws().is_empty());
    assert_eq!(scene.draws.capacity(), capacity);
}

#[test]
fn append_applies_outer_transform_to_draw_ops() {
    let mut child = Scene::new();
    child.fill(
        Fill::NonZero,
        Affine::translate((1.0, 2.0)),
        Color::WHITE,
        None,
        &Rect::new(0.0, 0.0, 1.0, 1.0),
    );
    let mut parent = Scene::new();
    parent.append(&child, Some(Affine::translate((5.0, 7.0))));

    let Draw::Fill { transform, .. } = &parent.draws()[0] else {
        panic!("expected fill");
    };
    assert_eq!(*transform, Affine::translate((6.0, 9.0)));
}

#[test]
fn fill_rect_and_stroke_rect_transform_without_path_allocation() {
    let mut child = Scene::new();
    let rect = Rect::new(-10.0, -5.0, 10.0, 5.0);
    child.fill_rect(Fill::NonZero, Affine::translate((1.0, 2.0)), Color::WHITE, None, rect);
    child.stroke_rect(
        &Stroke::new(2.0),
        Affine::translate((3.0, 4.0)),
        Color::BLACK,
        None,
        rect,
    );
    let mut parent = Scene::new();
    parent.append(&child, Some(Affine::translate((5.0, 7.0))));
    assert!(matches!(
        parent.draws()[0],
        Draw::FillRect {
            rect: r,
            transform,
            ..
        } if r == rect && transform == Affine::translate((6.0, 9.0))
    ));
    assert!(matches!(
        &parent.draws()[1],
        Draw::StrokeRect(s)
            if s.rect == rect && s.transform == Affine::translate((8.0, 11.0))
    ));
}

#[test]
fn scene_flags_track_special_draws_across_push_append_and_reset() {
    let mut plain = Scene::new();
    plain.fill_rect(
        Fill::NonZero,
        Affine::IDENTITY,
        Color::WHITE,
        None,
        Rect::new(0.0, 0.0, 10.0, 10.0),
    );
    plain.push_layer(
        Fill::NonZero,
        BlendMode::default(),
        0.5,
        Affine::IDENTITY,
        &Rect::new(0.0, 0.0, 10.0, 10.0),
    );
    plain.pop_layer();
    assert_eq!(plain.flags(), SceneFlags::EMPTY);

    let mut blended = Scene::new();
    blended.push_layer(
        Fill::NonZero,
        BlendMode::new(peniko::Mix::Multiply, peniko::Compose::SrcOver),
        1.0,
        Affine::IDENTITY,
        &Rect::new(0.0, 0.0, 10.0, 10.0),
    );
    blended.pop_layer();
    assert!(blended.flags().contains(SceneFlags::HAS_BACKDROP_BLEND));
    assert!(!blended.flags().intersects(SceneFlags::HAS_EFFECTS));

    plain.append(&blended, None);
    assert!(plain.flags().contains(SceneFlags::HAS_BACKDROP_BLEND));
    plain.draw_texture(1, Rect::new(0.0, 0.0, 4.0, 4.0), 1.0, Affine::IDENTITY);
    assert!(plain.flags().contains(SceneFlags::HAS_TEXTURE));

    plain.reset();
    assert_eq!(plain.flags(), SceneFlags::EMPTY);
}
