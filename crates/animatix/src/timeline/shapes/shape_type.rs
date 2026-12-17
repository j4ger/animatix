use super::*;

/// Discriminant for the kind of geometric shape an actor represents.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum ShapeType {
    /// Rectangle.
    #[default]
    Rect = 0,
    /// Ellipse (or arc when `arc_angles` are non-zero).
    Ellipse = 1,
    /// Line, optionally with an arrow tip.
    Line = 2,
    /// Polygon, regular or custom.
    Polygon = 3,
    /// Free-form path defined by Bézier commands.
    Path = 4,
    /// Graph / coordinate plane.
    Graph = 5,
    /// Plot curve.
    Plot = 6,
    /// Arrow with a dedicated arrowhead.
    Arrow = 7,
}

impl ShapeType {
    /// Map the six vector shape variants to [`ShapeKind`].
    pub const fn to_shape_kind(self) -> Option<ShapeKind> {
        match self {
            Self::Rect => Some(ShapeKind::Rect),
            Self::Ellipse => Some(ShapeKind::Ellipse),
            Self::Line => Some(ShapeKind::Line),
            Self::Polygon => Some(ShapeKind::Polygon),
            Self::Path => Some(ShapeKind::Path),
            Self::Arrow => Some(ShapeKind::Arrow),
            Self::Graph | Self::Plot => None,
        }
    }

    /// Canonical `.amx` primitive type name for the six vector shape variants.
    pub const fn vector_shape_name(self) -> Option<&'static str> {
        match self.to_shape_kind() {
            Some(kind) => Some(kind.as_str()),
            None => None,
        }
    }

    /// Return the static string name of this variant.
    pub const fn as_str(&self) -> &'static str {
        match self.vector_shape_name() {
            Some(name) => name,
            None => match self {
                Self::Graph => "Graph",
                Self::Plot => "Plot",
                _ => unreachable!(),
            },
        }
    }
}

impl From<ShapeKind> for ShapeType {
    fn from(kind: ShapeKind) -> Self {
        match kind {
            ShapeKind::Rect => Self::Rect,
            ShapeKind::Ellipse => Self::Ellipse,
            ShapeKind::Line => Self::Line,
            ShapeKind::Polygon => Self::Polygon,
            ShapeKind::Path => Self::Path,
            ShapeKind::Arrow => Self::Arrow,
        }
    }
}

impl std::str::FromStr for ShapeType {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if let Some(kind) = ShapeKind::from_type_name(s) {
            return Ok(Self::from(kind));
        }
        match s {
            "Graph" => Ok(Self::Graph),
            "PlotCurve" => Ok(Self::Plot),
            _ => Err(()),
        }
    }
}

impl std::fmt::Display for ShapeType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.as_str())
    }
}

impl From<u32> for ShapeType {
    fn from(value: u32) -> Self {
        match value {
            0 => Self::Rect,
            1 => Self::Ellipse,
            2 => Self::Line,
            3 => Self::Polygon,
            4 => Self::Path,
            5 => Self::Graph,
            6 => Self::Plot,
            7 => Self::Arrow,
            _ => Self::Rect,
        }
    }
}

impl Interpolate for ShapeType {
    fn interpolate(&self, other: &Self, t: f32) -> Self {
        if t < 0.5 { *self } else { *other }
    }
}
