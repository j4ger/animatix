//! Deterministic, span-free canonical hashing for Animatix AST nodes.
//!
//! All source spans (`Span`, `ByteSpan`), standalone `Stmt::Comment` nodes, and
//! trailing property comments are excluded so whitespace, line-number, and
//! comment edits produce identical hashes. Matches on AST enums are exhaustive
//! so adding a new variant forces updating the canonical hash at compile time.

use crate::ast::{
    AssignOp, BinaryOp, CallArgument, ComponentDef, CueGroup, CueHeader, Expr, InlineItem,
    InstanceScope, LoopPattern, MatchPattern, Modifier, ParamDef, PlanBody, PositionalArg,
    Property, Stmt, TargetSegment, Time, Transition, TypeAnnotation, UnaryOp,
};
use crate::easing::Easing;
use crate::module::FnTemplate;

const FNV_OFFSET_BASIS_128: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
const FNV_PRIME_128: u128 = 0x0000_0000_0100_0000_0000_0000_0000_013b;

/// Byte-sink trait for deterministic, length-prefixed canonical AST hashing.
///
/// Implement [`CanonicalHasher::write_raw`] for any digest algorithm (such as
/// [`Fnv1a128`], SHA-256, or BLAKE3) to hash AST nodes without extra allocations
/// or crate dependencies.
pub trait CanonicalHasher {
    /// Feed raw bytes into the underlying hash state.
    fn write_raw(&mut self, bytes: &[u8]);

    /// Feed a single domain-separator or enum discriminant byte.
    #[inline]
    fn tag(&mut self, tag: u8) {
        self.write_raw(&[tag]);
    }

    /// Feed a boolean value as `0u8` or `1u8`.
    #[inline]
    fn bool(&mut self, v: bool) {
        self.tag(u8::from(v));
    }

    /// Feed a `u64` in little-endian byte order.
    #[inline]
    fn u64(&mut self, v: u64) {
        self.write_raw(&v.to_le_bytes());
    }

    /// Feed an `i64` in little-endian byte order.
    #[inline]
    fn i64(&mut self, v: i64) {
        self.write_raw(&v.to_le_bytes());
    }

    /// Feed a `u128` in little-endian byte order.
    #[inline]
    fn u128(&mut self, v: u128) {
        self.write_raw(&v.to_le_bytes());
    }

    /// Feed a `usize` width-independently as a little-endian `u64`.
    #[inline]
    fn usize(&mut self, v: usize) {
        self.u64(v as u64);
    }

    /// Feed an `f32` using IEEE-754 bits with canonical NaN normalization.
    #[inline]
    fn f32(&mut self, v: f32) {
        let bits = if v.is_nan() {
            f32::NAN.to_bits()
        } else {
            v.to_bits()
        };
        self.write_raw(&bits.to_le_bytes());
    }

    /// Feed an `f64` using IEEE-754 bits with canonical NaN normalization.
    #[inline]
    fn f64(&mut self, v: f64) {
        let bits = if v.is_nan() {
            f64::NAN.to_bits()
        } else {
            v.to_bits()
        };
        self.u64(bits);
    }

    /// Feed a length-prefixed byte slice.
    #[inline]
    fn bytes(&mut self, data: &[u8]) {
        self.usize(data.len());
        self.write_raw(data);
    }

    /// Feed a length-prefixed UTF-8 string.
    #[inline]
    fn str(&mut self, s: &str) {
        self.bytes(s.as_bytes());
    }
}

/// Deterministic 128-bit FNV-1a hasher implementing [`CanonicalHasher`].
#[derive(Clone, Debug)]
pub struct Fnv1a128 {
    state: u128,
}

impl Default for Fnv1a128 {
    fn default() -> Self {
        Self::new()
    }
}

impl Fnv1a128 {
    /// Create a new 128-bit FNV-1a hasher at the standard offset basis.
    pub fn new() -> Self {
        Self {
            state: FNV_OFFSET_BASIS_128,
        }
    }

    /// Create a new 128-bit FNV-1a hasher seeded with a length-prefixed domain separator.
    pub fn with_domain(domain: &[u8]) -> Self {
        let mut h = Self::new();
        h.bytes(domain);
        h
    }

    /// Finalize and return the 128-bit hash value.
    #[inline]
    pub fn finish(self) -> u128 {
        self.state
    }
}

impl CanonicalHasher for Fnv1a128 {
    #[inline]
    fn write_raw(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.state ^= b as u128;
            self.state = self.state.wrapping_mul(FNV_PRIME_128);
        }
    }
}

/// Hash a slice of statements, omitting standalone [`Stmt::Comment`] nodes.
pub fn hash_stmts<H: CanonicalHasher + ?Sized>(h: &mut H, stmts: &[Stmt]) {
    let non_comment_count = stmts.iter().filter(|s| !matches!(s, Stmt::Comment(..))).count();
    h.usize(non_comment_count);
    for stmt in stmts {
        if !matches!(stmt, Stmt::Comment(..)) {
            hash_stmt(h, stmt);
        }
    }
}

/// Hash a single [`Stmt`] canonically, ignoring all source spans and comments.
pub fn hash_stmt<H: CanonicalHasher + ?Sized>(h: &mut H, stmt: &Stmt) {
    match stmt {
        Stmt::Comment(_, _) => {},
        Stmt::StateDecl { .. }
        | Stmt::LetDecl { .. }
        | Stmt::Assignment { .. }
        | Stmt::Conditional { .. }
        | Stmt::Block { .. }
        | Stmt::Return { .. }
        | Stmt::Expr { .. }
        | Stmt::Match { .. }
        | Stmt::ForLoop { .. }
        | Stmt::Evolve { .. } => hash_eval_stmt(h, stmt),
        Stmt::ActorDecl { .. }
        | Stmt::TypeAlias { .. }
        | Stmt::Import { .. }
        | Stmt::Keyframe { .. }
        | Stmt::RelativeKeyframe { .. }
        | Stmt::RelativeEndKeyframe { .. }
        | Stmt::Sequence { .. }
        | Stmt::Stagger { .. }
        | Stmt::Always { .. } => hash_timeline_stmt(h, stmt),
        Stmt::ReactiveBinding { .. }
        | Stmt::PublicProp { .. }
        | Stmt::ComponentDef(_, _)
        | Stmt::FnDecl { .. }
        | Stmt::Config { .. }
        | Stmt::Scene { .. }
        | Stmt::Play { .. }
        | Stmt::Step { .. } => hash_decl_and_scene_stmt(h, stmt),
    }
}

fn hash_eval_stmt<H: CanonicalHasher + ?Sized>(h: &mut H, stmt: &Stmt) {
    match stmt {
        Stmt::StateDecl {
            is_pub,
            name,
            value,
            span: _,
        } => {
            h.tag(0x10);
            h.bool(*is_pub);
            h.str(name);
            hash_expr(h, value);
        },
        Stmt::LetDecl {
            is_pub,
            name,
            value,
            span: _,
        } => {
            h.tag(0x11);
            h.bool(*is_pub);
            h.str(name);
            hash_expr(h, value);
        },
        Stmt::Assignment {
            target,
            property,
            op,
            value,
            modifiers,
            easing,
            value_span: _,
            span: _,
        } => {
            h.tag(0x12);
            hash_target_segments(h, target);
            h.str(property);
            hash_assign_op(h, *op);
            hash_expr(h, value);
            hash_modifiers(h, modifiers);
            hash_opt_easing(h, easing.as_ref());
        },
        Stmt::Conditional {
            condition,
            then_branch,
            else_branch,
            span: _,
        } => {
            h.tag(0x13);
            hash_expr(h, condition);
            hash_stmts(h, then_branch);
            hash_opt(h, else_branch.as_deref(), hash_stmts);
        },
        Stmt::Block {
            body,
            instance_scope,
            span: _,
        } => {
            h.tag(0x14);
            hash_stmts(h, body);
            hash_opt(h, instance_scope.as_ref(), hash_instance_scope);
        },
        Stmt::Return { value, span: _ } => {
            h.tag(0x15);
            hash_opt(h, value.as_ref(), hash_expr);
        },
        Stmt::Expr {
            expr,
            modifiers,
            span: _,
        } => {
            h.tag(0x16);
            hash_expr(h, expr);
            hash_modifiers(h, modifiers);
        },
        Stmt::Match {
            scrutinee,
            arms,
            span: _,
        } => {
            h.tag(0x17);
            hash_expr(h, scrutinee);
            h.usize(arms.len());
            for (pat, body) in arms {
                hash_match_pattern(h, pat);
                hash_stmts(h, body);
            }
        },
        Stmt::ForLoop {
            var,
            index_var,
            iterable,
            body,
            modifiers,
            span: _,
        } => {
            h.tag(0x18);
            hash_loop_pattern(h, var);
            hash_opt_str(h, index_var.as_deref());
            hash_expr(h, iterable);
            hash_modifiers(h, modifiers);
            hash_stmts(h, body);
        },
        Stmt::Evolve {
            modifiers,
            body,
            span: _,
        } => {
            h.tag(0x19);
            hash_modifiers(h, modifiers);
            hash_stmts(h, body);
        },
        _ => unreachable!("dispatched from exhaustive hash_stmt"),
    }
}

fn hash_timeline_stmt<H: CanonicalHasher + ?Sized>(h: &mut H, stmt: &Stmt) {
    match stmt {
        Stmt::ActorDecl {
            is_pub,
            is_anonymous,
            label,
            array_index,
            ty,
            positional_args,
            props,
            modifiers,
            children,
            span: _,
        } => {
            h.tag(0x1A);
            h.bool(*is_pub);
            h.bool(*is_anonymous);
            h.str(label);
            hash_opt(h, array_index.as_ref(), hash_expr);
            h.str(ty);
            hash_positional_args(h, positional_args);
            hash_properties(h, props);
            hash_modifiers(h, modifiers);
            hash_inline_items(h, children);
        },
        Stmt::TypeAlias {
            is_pub,
            name,
            annotation,
            span: _,
        } => {
            h.tag(0x1B);
            h.bool(*is_pub);
            h.str(name);
            hash_type_annotation(h, annotation);
        },
        Stmt::Import {
            path,
            alias,
            span: _,
        } => {
            h.tag(0x1C);
            h.str(path);
            hash_opt_str(h, alias.as_deref());
        },
        Stmt::Keyframe {
            time,
            modifiers,
            cue_group,
            body,
            span: _,
        } => {
            h.tag(0x1D);
            hash_time(h, time);
            hash_keyframe_tail(h, modifiers, cue_group.as_deref(), body);
        },
        Stmt::RelativeKeyframe {
            offset,
            modifiers,
            cue_group,
            body,
            span: _,
        } => {
            h.tag(0x1E);
            hash_time(h, offset);
            hash_keyframe_tail(h, modifiers, cue_group.as_deref(), body);
        },
        Stmt::RelativeEndKeyframe {
            offset,
            negative,
            modifiers,
            cue_group,
            body,
            span: _,
        } => {
            h.tag(0x1F);
            hash_opt(h, offset.as_ref(), hash_time);
            h.bool(*negative);
            hash_keyframe_tail(h, modifiers, cue_group.as_deref(), body);
        },
        Stmt::Sequence { body, span: _ } => {
            h.tag(0x40);
            hash_stmts(h, body);
        },
        Stmt::Stagger {
            modifiers,
            body,
            span: _,
        } => {
            h.tag(0x41);
            hash_modifiers(h, modifiers);
            hash_stmts(h, body);
        },
        Stmt::Always { body, span: _ } => {
            h.tag(0x42);
            hash_stmts(h, body);
        },
        _ => unreachable!("dispatched from exhaustive hash_stmt"),
    }
}

fn hash_decl_and_scene_stmt<H: CanonicalHasher + ?Sized>(h: &mut H, stmt: &Stmt) {
    match stmt {
        Stmt::ReactiveBinding {
            target,
            property,
            value,
            value_span: _,
            span: _,
        } => {
            h.tag(0x43);
            hash_target_segments(h, target);
            h.str(property);
            hash_expr(h, value);
        },
        Stmt::PublicProp {
            is_default,
            target,
            property,
            alias,
            owner,
            span: _,
        } => {
            h.tag(0x44);
            h.bool(*is_default);
            hash_target_segments(h, target);
            h.str(property);
            hash_opt_str(h, alias.as_deref());
            hash_target_segments(h, owner);
        },
        Stmt::ComponentDef(def, _) => {
            h.tag(0x45);
            hash_component_def(h, def);
        },
        Stmt::FnDecl {
            is_pub,
            name,
            params,
            return_type,
            body,
            span: _,
        } => {
            h.tag(0x46);
            h.bool(*is_pub);
            h.str(name);
            hash_param_defs(h, params);
            hash_opt_type_annotation(h, return_type.as_ref());
            hash_stmts(h, body);
        },
        Stmt::Config { settings, span: _ } => {
            h.tag(0x47);
            hash_properties(h, settings);
        },
        Stmt::Scene {
            name,
            config,
            body,
            span: _,
        } => {
            h.tag(0x48);
            h.str(name);
            hash_properties(h, config);
            hash_stmts(h, body);
        },
        Stmt::Play {
            scene_name,
            transition,
            span: _,
        } => {
            h.tag(0x49);
            h.str(scene_name);
            hash_opt(h, transition.as_ref(), hash_transition);
        },
        Stmt::Step { index, span: _ } => {
            h.tag(0x4A);
            hash_opt(h, index.as_ref(), |h, idx| h.u64(*idx));
        },
        _ => unreachable!("dispatched from exhaustive hash_stmt"),
    }
}

/// Hash a single [`Expr`] canonically, ignoring all source spans and comments.
pub fn hash_expr<H: CanonicalHasher + ?Sized>(h: &mut H, expr: &Expr) {
    match expr {
        Expr::Num(n) => {
            h.tag(0x20);
            h.f64(*n);
        },
        Expr::Percent(n) => {
            h.tag(0x21);
            h.f64(*n);
        },
        Expr::Duration(n) => {
            h.tag(0x22);
            h.f64(*n);
        },
        Expr::Str(s) => {
            h.tag(0x23);
            h.str(s);
        },
        Expr::Bool(b) => {
            h.tag(0x24);
            h.bool(*b);
        },
        Expr::Null => h.tag(0x25),
        Expr::Unit => h.tag(0x26),
        Expr::Color(rgba) => {
            h.tag(0x27);
            h.write_raw(rgba);
        },
        Expr::Ident(s) => {
            h.tag(0x28);
            h.str(s);
        },
        Expr::Path(parts) => {
            h.tag(0x29);
            hash_strings(h, parts);
        },
        Expr::QualifiedPath(parts) => {
            h.tag(0x2A);
            hash_strings(h, parts);
        },
        Expr::Field(recv, field) => {
            h.tag(0x2B);
            hash_expr(h, recv);
            h.str(field);
        },
        Expr::Index(recv, idx) => {
            h.tag(0x2C);
            hash_expr(h, recv);
            hash_expr(h, idx);
        },
        Expr::Tuple(items) => {
            h.tag(0x2D);
            hash_exprs(h, items);
        },
        Expr::List(items) => {
            h.tag(0x2E);
            hash_exprs(h, items);
        },
        Expr::Binary(l, op, r) => {
            h.tag(0x2F);
            hash_binary_op(h, op);
            hash_expr(h, l);
            hash_expr(h, r);
        },
        Expr::Unary(op, inner) => {
            h.tag(0x30);
            hash_unary_op(h, op);
            hash_expr(h, inner);
        },
        Expr::Call(callee, args) => {
            h.tag(0x31);
            hash_expr(h, callee);
            h.usize(args.len());
            for CallArgument {
                name,
                value,
                byte_span: _,
            } in args
            {
                hash_opt_str(h, name.as_deref());
                hash_expr(h, value);
            }
        },
        Expr::Closure(params, body) => {
            h.tag(0x32);
            hash_strings(h, params);
            hash_expr(h, body);
        },
        Expr::LetChain(bindings, tail) => {
            h.tag(0x33);
            h.usize(bindings.len());
            for (name, val) in bindings {
                h.str(name);
                hash_expr(h, val);
            }
            hash_expr(h, tail);
        },
        Expr::Conditional(c, t, e) => {
            h.tag(0x34);
            hash_expr(h, c);
            hash_expr(h, t);
            hash_expr(h, e);
        },
        Expr::Match(scrutinee, arms) => {
            h.tag(0x35);
            hash_expr(h, scrutinee);
            h.usize(arms.len());
            for (pat, body) in arms {
                hash_match_pattern(h, pat);
                hash_expr(h, body);
            }
        },
        Expr::Construct(ty, props) => {
            h.tag(0x36);
            h.str(ty);
            hash_properties(h, props);
        },
        Expr::Timeline(plan) => {
            h.tag(0x37);
            hash_plan_body(h, plan);
        },
        Expr::Sequence(plan) => {
            h.tag(0x38);
            hash_plan_body(h, plan);
        },
        Expr::Stagger { modifiers, plan } => {
            h.tag(0x39);
            hash_modifiers(h, modifiers);
            hash_plan_body(h, plan);
        },
    }
}

/// Hash a single [`Modifier`] canonically.
pub fn hash_modifier<H: CanonicalHasher + ?Sized>(h: &mut H, m: &Modifier) {
    hash_opt_str(h, m.name.as_deref());
    hash_expr(h, &m.value);
}

/// Hash a single [`ParamDef`] canonically.
pub fn hash_param_def<H: CanonicalHasher + ?Sized>(h: &mut H, p: &ParamDef) {
    h.str(&p.name);
    hash_opt_type_annotation(h, p.param_type.as_ref());
    hash_opt(h, p.default.as_ref(), hash_expr);
}

/// Hash an optional [`TypeAnnotation`] canonically.
pub fn hash_opt_type_annotation<H: CanonicalHasher + ?Sized>(
    h: &mut H,
    ty: Option<&TypeAnnotation>,
) {
    hash_opt(h, ty, hash_type_annotation);
}

/// Hash a [`TypeAnnotation`] canonically.
pub fn hash_type_annotation<H: CanonicalHasher + ?Sized>(h: &mut H, ty: &TypeAnnotation) {
    match ty {
        TypeAnnotation::Num => h.tag(0),
        TypeAnnotation::Duration => h.tag(1),
        TypeAnnotation::Timeline => h.tag(2),
        TypeAnnotation::Unit => h.tag(3),
        TypeAnnotation::Str => h.tag(4),
        TypeAnnotation::Bool => h.tag(5),
        TypeAnnotation::Vec2 => h.tag(6),
        TypeAnnotation::Vec3 => h.tag(7),
        TypeAnnotation::Vec4 => h.tag(8),
        TypeAnnotation::Color => h.tag(9),
        TypeAnnotation::Easing => h.tag(10),
        TypeAnnotation::Actor => h.tag(11),
        TypeAnnotation::Scene => h.tag(12),
        TypeAnnotation::List(inner) => {
            h.tag(13);
            hash_type_annotation(h, inner);
        },
        TypeAnnotation::Tuple(items) => {
            h.tag(14);
            h.usize(items.len());
            for item in items {
                hash_type_annotation(h, item);
            }
        },
        TypeAnnotation::Function { params, ret } => {
            h.tag(15);
            h.usize(params.len());
            for param in params {
                hash_type_annotation(h, param);
            }
            hash_type_annotation(h, ret);
        },
        TypeAnnotation::Union(types) => {
            h.tag(16);
            h.usize(types.len());
            for ty in types {
                hash_type_annotation(h, ty);
            }
        },
        TypeAnnotation::Enum(variants) => {
            h.tag(17);
            hash_strings(h, variants);
        },
        TypeAnnotation::Alias(name) => {
            h.tag(18);
            h.str(name);
        },
        TypeAnnotation::Any => h.tag(19),
    }
}

/// Hash an [`Easing`] curve canonically.
pub fn hash_easing<H: CanonicalHasher + ?Sized>(h: &mut H, easing: &Easing) {
    match easing {
        Easing::Linear => h.tag(0),
        Easing::EaseIn => h.tag(1),
        Easing::EaseOut => h.tag(2),
        Easing::EaseInOut => h.tag(3),
        Easing::Bounce => h.tag(4),
        Easing::Elastic => h.tag(5),
        Easing::Back => h.tag(6),
        Easing::Expo => h.tag(7),
        Easing::ExpoOut => h.tag(8),
        Easing::ExpoInOut => h.tag(9),
        Easing::Spring { damping, frequency } => {
            h.tag(10);
            h.f32(*damping);
            h.f32(*frequency);
        },
        Easing::SpringV0 {
            damping,
            frequency,
            v0,
        } => {
            h.tag(11);
            h.f32(*damping);
            h.f32(*frequency);
            h.f32(*v0);
        },
        Easing::CubicBezier(pts) => {
            h.tag(12);
            for p in pts {
                h.f32(*p);
            }
        },
        Easing::BounceOut => h.tag(13),
        Easing::ElasticOut => h.tag(14),
        Easing::BackOut => h.tag(15),
        Easing::SpringOut { damping, frequency } => {
            h.tag(16);
            h.f32(*damping);
            h.f32(*frequency);
        },
        Easing::SpringV0Out {
            damping,
            frequency,
            v0,
        } => {
            h.tag(17);
            h.f32(*damping);
            h.f32(*frequency);
            h.f32(*v0);
        },
    }
}

fn hash_keyframe_tail<H: CanonicalHasher + ?Sized>(
    h: &mut H,
    modifiers: &[Modifier],
    cue_group: Option<&CueGroup>,
    body: &[Stmt],
) {
    hash_modifiers(h, modifiers);
    hash_opt(h, cue_group, hash_cue_group);
    hash_stmts(h, body);
}

fn hash_opt<H: CanonicalHasher + ?Sized, T: ?Sized>(
    h: &mut H,
    opt: Option<&T>,
    f: impl FnOnce(&mut H, &T),
) {
    match opt {
        Some(v) => {
            h.tag(1);
            f(h, v);
        },
        None => h.tag(0),
    }
}

fn hash_opt_str<H: CanonicalHasher + ?Sized>(h: &mut H, s: Option<&str>) {
    hash_opt(h, s, |h, v| h.str(v));
}

fn hash_strings<H: CanonicalHasher + ?Sized>(h: &mut H, items: &[String]) {
    h.usize(items.len());
    for s in items {
        h.str(s);
    }
}

fn hash_exprs<H: CanonicalHasher + ?Sized>(h: &mut H, exprs: &[Expr]) {
    h.usize(exprs.len());
    for expr in exprs {
        hash_expr(h, expr);
    }
}

fn hash_modifiers<H: CanonicalHasher + ?Sized>(h: &mut H, modifiers: &[Modifier]) {
    h.usize(modifiers.len());
    for m in modifiers {
        hash_modifier(h, m);
    }
}

fn hash_param_defs<H: CanonicalHasher + ?Sized>(h: &mut H, params: &[ParamDef]) {
    h.usize(params.len());
    for p in params {
        hash_param_def(h, p);
    }
}

fn hash_positional_args<H: CanonicalHasher + ?Sized>(h: &mut H, args: &[PositionalArg]) {
    h.usize(args.len());
    for PositionalArg { value, span: _ } in args {
        hash_expr(h, value);
    }
}

fn hash_properties<H: CanonicalHasher + ?Sized>(h: &mut H, props: &[Property]) {
    h.usize(props.len());
    for Property {
        name,
        value,
        value_span: _,
        trailing_comment: _,
    } in props
    {
        h.str(name);
        hash_expr(h, value);
    }
}

fn hash_target_segments<H: CanonicalHasher + ?Sized>(h: &mut H, target: &[TargetSegment]) {
    h.usize(target.len());
    for seg in target {
        hash_target_segment(h, seg);
    }
}

fn hash_target_segment<H: CanonicalHasher + ?Sized>(h: &mut H, seg: &TargetSegment) {
    match seg {
        TargetSegment::Static(s) => {
            h.tag(0);
            h.str(s);
        },
        TargetSegment::Indexed { base, index } => {
            h.tag(1);
            h.str(base);
            hash_expr(h, index);
        },
        TargetSegment::Wildcard { base } => {
            h.tag(2);
            h.str(base);
        },
        TargetSegment::Slice { base, start, end } => {
            h.tag(3);
            h.str(base);
            hash_expr(h, start);
            hash_expr(h, end);
        },
    }
}

fn hash_assign_op<H: CanonicalHasher + ?Sized>(h: &mut H, op: AssignOp) {
    h.tag(match op {
        AssignOp::Set => 0,
        AssignOp::AddAssign => 1,
        AssignOp::SubAssign => 2,
        AssignOp::MulAssign => 3,
    });
}

fn hash_binary_op<H: CanonicalHasher + ?Sized>(h: &mut H, op: &BinaryOp) {
    h.tag(match op {
        BinaryOp::Add => 0,
        BinaryOp::Sub => 1,
        BinaryOp::Mul => 2,
        BinaryOp::Div => 3,
        BinaryOp::Mod => 4,
        BinaryOp::Pow => 5,
        BinaryOp::Eq => 6,
        BinaryOp::Neq => 7,
        BinaryOp::Lt => 8,
        BinaryOp::Gt => 9,
        BinaryOp::Lte => 10,
        BinaryOp::Gte => 11,
        BinaryOp::And => 12,
        BinaryOp::Or => 13,
    });
}

fn hash_unary_op<H: CanonicalHasher + ?Sized>(h: &mut H, op: &UnaryOp) {
    h.tag(match op {
        UnaryOp::Neg => 0,
        UnaryOp::Not => 1,
        UnaryOp::Ref => 2,
    });
}

fn hash_opt_easing<H: CanonicalHasher + ?Sized>(h: &mut H, easing: Option<&Easing>) {
    hash_opt(h, easing, hash_easing);
}

fn hash_loop_pattern<H: CanonicalHasher + ?Sized>(h: &mut H, pat: &LoopPattern) {
    match pat {
        LoopPattern::Single(name) => {
            h.tag(0);
            h.str(name);
        },
        LoopPattern::Tuple(names) => {
            h.tag(1);
            hash_strings(h, names);
        },
    }
}

fn hash_match_pattern<H: CanonicalHasher + ?Sized>(h: &mut H, pat: &MatchPattern) {
    match pat {
        MatchPattern::Wildcard => h.tag(0),
        MatchPattern::Num(n) => {
            h.tag(1);
            h.f64(*n);
        },
        MatchPattern::Str(s) => {
            h.tag(2);
            h.str(s);
        },
        MatchPattern::Bool(b) => {
            h.tag(3);
            h.bool(*b);
        },
        MatchPattern::Range(a, b) => {
            h.tag(4);
            hash_match_pattern(h, a);
            hash_match_pattern(h, b);
        },
        MatchPattern::Or(pats) => {
            h.tag(5);
            h.usize(pats.len());
            for p in pats {
                hash_match_pattern(h, p);
            }
        },
        MatchPattern::Tuple(pats) => {
            h.tag(6);
            h.usize(pats.len());
            for p in pats {
                hash_match_pattern(h, p);
            }
        },
    }
}

fn hash_time<H: CanonicalHasher + ?Sized>(h: &mut H, time: &Time) {
    match time {
        Time::Seconds(s) => {
            h.tag(0);
            h.f64(*s);
        },
        Time::Milliseconds(ms) => {
            h.tag(1);
            h.u64(*ms);
        },
        Time::Beats(b) => {
            h.tag(2);
            h.f64(*b);
        },
        Time::Expression(expr) => {
            h.tag(3);
            hash_expr(h, expr);
        },
        Time::SpeechMarker {
            track,
            marker,
            offset_ms,
        } => {
            h.tag(4);
            h.str(track);
            h.str(marker);
            h.i64(*offset_ms);
        },
        Time::SpeechWord {
            track,
            word,
            occurrence,
            offset_ms,
        } => {
            h.tag(5);
            h.str(track);
            h.str(word);
            h.usize(*occurrence);
            h.i64(*offset_ms);
        },
    }
}

fn hash_cue_header<H: CanonicalHasher + ?Sized>(h: &mut H, header: &CueHeader) {
    match header {
        CueHeader::Absolute { time, modifiers } => {
            h.tag(0);
            hash_time(h, time);
            hash_modifiers(h, modifiers);
        },
        CueHeader::Relative { offset, modifiers } => {
            h.tag(1);
            hash_time(h, offset);
            hash_modifiers(h, modifiers);
        },
        CueHeader::RelativeEnd {
            offset,
            negative,
            modifiers,
        } => {
            h.tag(2);
            hash_opt(h, offset.as_ref(), hash_time);
            h.bool(*negative);
            hash_modifiers(h, modifiers);
        },
    }
}

fn hash_cue_group<H: CanonicalHasher + ?Sized>(h: &mut H, group: &CueGroup) {
    h.usize(group.preceding.len());
    for header in &group.preceding {
        hash_cue_header(h, header);
    }
    hash_strings(h, &group.names);
}

fn hash_inline_items<H: CanonicalHasher + ?Sized>(h: &mut H, items: &[InlineItem]) {
    h.usize(items.len());
    for item in items {
        hash_inline_item(h, item);
    }
}

fn hash_inline_item<H: CanonicalHasher + ?Sized>(h: &mut H, item: &InlineItem) {
    match item {
        InlineItem::Anonymous {
            ty,
            positional_args,
            props,
            modifiers,
            children,
        } => {
            h.tag(0);
            h.str(ty);
            hash_positional_args(h, positional_args);
            hash_properties(h, props);
            hash_modifiers(h, modifiers);
            hash_inline_items(h, children);
        },
        InlineItem::Labeled {
            label,
            span: _,
            array_index,
            ty,
            positional_args,
            props,
            modifiers,
            children,
        } => {
            h.tag(1);
            h.str(label);
            hash_opt(h, array_index.as_ref(), hash_expr);
            h.str(ty);
            hash_positional_args(h, positional_args);
            hash_properties(h, props);
            hash_modifiers(h, modifiers);
            hash_inline_items(h, children);
        },
        InlineItem::ForLoop {
            var,
            index_var,
            iterable,
            body,
        } => {
            h.tag(2);
            hash_loop_pattern(h, var);
            hash_opt_str(h, index_var.as_deref());
            hash_expr(h, iterable);
            hash_inline_items(h, body);
        },
        InlineItem::ComponentBody(stmts) => {
            h.tag(3);
            hash_stmts(h, stmts);
        },
        InlineItem::SlotMarker => h.tag(4),
        InlineItem::SlotFill { slot, items } => {
            h.tag(5);
            h.str(slot);
            hash_inline_items(h, items);
        },
        InlineItem::Expr(expr, _) => {
            h.tag(6);
            hash_expr(h, expr);
        },
        InlineItem::LetDecl { name, value, .. } => {
            h.tag(7);
            h.str(name);
            hash_expr(h, value);
        },
    }
}

fn hash_component_def<H: CanonicalHasher + ?Sized>(h: &mut H, def: &ComponentDef) {
    let ComponentDef {
        is_pub,
        name,
        params,
        body,
    } = def;
    h.bool(*is_pub);
    h.str(name);
    hash_param_defs(h, params);
    hash_stmts(h, body);
}

fn hash_instance_scope<H: CanonicalHasher + ?Sized>(h: &mut H, scope: &InstanceScope) {
    let InstanceScope {
        label,
        index,
        index_position,
        prologue_len,
    } = scope;
    h.str(label);
    hash_expr(h, index);
    h.usize(*index_position);
    h.usize(*prologue_len);
}

fn hash_transition<H: CanonicalHasher + ?Sized>(h: &mut H, transition: &Transition) {
    let Transition {
        id,
        duration_ms,
        easing,
    } = transition;
    h.str(id);
    h.u64(*duration_ms);
    hash_easing(h, easing);
}

fn hash_plan_body<H: CanonicalHasher + ?Sized>(h: &mut H, plan: &PlanBody) {
    let PlanBody {
        statements,
        instance_methods,
    } = plan;
    hash_stmts(h, statements);
    let mut actors: Vec<&String> = instance_methods.keys().collect();
    actors.sort();
    h.usize(actors.len());
    for actor in actors {
        h.str(actor);
        let methods = &instance_methods[actor];
        let mut fn_names: Vec<&String> = methods.keys().collect();
        fn_names.sort();
        h.usize(fn_names.len());
        for fn_name in fn_names {
            h.str(fn_name);
            hash_fn_template(h, &methods[fn_name]);
        }
    }
}

fn hash_fn_template<H: CanonicalHasher + ?Sized>(h: &mut H, tpl: &FnTemplate) {
    let FnTemplate {
        params,
        return_type,
        body,
        is_pub,
        definition_path,
        span: _,
        instance_index,
        component_captures,
    } = tpl;
    h.bool(*is_pub);
    h.str(&definition_path.to_string_lossy());
    hash_param_defs(h, params);
    hash_opt_type_annotation(h, return_type.as_ref());
    hash_stmts(h, body);
    hash_opt(h, instance_index.as_ref(), hash_expr);
    hash_strings(h, component_captures);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse_source;

    fn hash_source(src: &str) -> u128 {
        let (parsed, errors) = parse_source(src);
        assert!(errors.is_empty(), "unexpected parse errors: {errors:?}");
        let stmts = parsed.expect("source should parse cleanly");
        let mut h = Fnv1a128::new();
        hash_stmts(&mut h, &stmts);
        h.finish()
    }

    #[test]
    fn identical_asts_with_different_spans_whitespace_and_comments_hash_equally() {
        let src_a = r#"
evolve [dt: 1/120, from: 0s, to: 2s] {
    pub state x = 1.0
    state v = 0.0
    v += (-4.0 * x) * dt
    x += v * dt
}
"#;
        let src_b = r#"
// Leading comment shifting all line numbers and byte spans


// Another comment
evolve [ dt: 1 / 120 ,  from: 0s ,  to: 2s ] {
    // Inner comment should be stripped
    pub state x = 1.0

    state v = 0.0
    // Comment between updates
    v += (-4.0 * x) * dt
    x += v * dt
}
"#;
        assert_eq!(hash_source(src_a), hash_source(src_b));
    }

    #[test]
    fn semantically_different_expressions_and_statements_hash_distinctly() {
        let base = "let x = a + b";
        let diff_op = "let x = a - b";
        let diff_name = "let y = a + b";
        let diff_pub = "pub let x = a + b";
        let diff_lit = "let x = a + 1";

        let h_base = hash_source(base);
        assert_ne!(h_base, hash_source(diff_op));
        assert_ne!(h_base, hash_source(diff_name));
        assert_ne!(h_base, hash_source(diff_pub));
        assert_ne!(h_base, hash_source(diff_lit));
    }

    #[test]
    fn custom_canonical_hasher_receives_deterministic_bytes() {
        struct VecSink(Vec<u8>);
        impl CanonicalHasher for VecSink {
            fn write_raw(&mut self, bytes: &[u8]) {
                self.0.extend_from_slice(bytes);
            }
        }

        let expr_a = Expr::Binary(
            Box::new(Expr::Num(2.0)),
            BinaryOp::Mul,
            Box::new(Expr::Ident("x".into())),
        );
        let expr_b = Expr::Binary(
            Box::new(Expr::Num(2.0)),
            BinaryOp::Add,
            Box::new(Expr::Ident("x".into())),
        );

        let mut sink_a1 = VecSink(Vec::new());
        let mut sink_a2 = VecSink(Vec::new());
        let mut sink_b = VecSink(Vec::new());
        hash_expr(&mut sink_a1, &expr_a);
        hash_expr(&mut sink_a2, &expr_a);
        hash_expr(&mut sink_b, &expr_b);

        assert_eq!(sink_a1.0, sink_a2.0);
        assert_ne!(sink_a1.0, sink_b.0);
    }

    #[test]
    fn nan_floats_canonicalize_consistently() {
        let mut h1 = Fnv1a128::new();
        let mut h2 = Fnv1a128::new();
        let nan_a = f64::from_bits(0x7ff8_0000_0000_0001);
        let nan_b = f64::from_bits(0x7ff8_0000_0000_0002);
        hash_expr(&mut h1, &Expr::Num(nan_a));
        hash_expr(&mut h2, &Expr::Num(nan_b));
        assert_eq!(h1.finish(), h2.finish());
    }
}
