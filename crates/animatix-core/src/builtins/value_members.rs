//! Authoritative standard value methods, value read-only fields, and collection
//! operations.
//!
//! Static typing (`animatix-syntax`) and runtime dispatch (`animatix`) both
//! match exhaustively on these enums (without `_ =>` catch-alls), turning any
//! drift between the type checker and runtime into a compile error.

use crate::callable::CallableType;

/// Coarse receiver kind for standard value methods and read-only fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ValueReceiver {
    /// UTF-8 string (`Str`).
    Str,
    /// Homogeneous list (`List<T>`).
    List,
    /// Floating-point number (`Num`).
    Num,
    /// 2-D vector (`Vec2`).
    Vec2,
    /// 3-D vector (`Vec3`).
    Vec3,
}

/// Return-type rule for a [`ValueMethod`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MethodReturn {
    /// Fixed concrete return type.
    Fixed(CallableType),
    /// Returns the element type `T` of a `List<T>` receiver.
    ListElement,
}

/// Standard operation methods on built-in values (invoked with `(...)`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ValueMethod {
    /// `Str.split(delim) -> List<Str>`
    StrSplit,
    /// `Str.contains(needle) -> Bool`
    StrContains,
    /// `Str.trim() -> Str`
    StrTrim,
    /// `Str.starts_with(prefix) -> Bool`
    StrStartsWith,
    /// `Str.ends_with(suffix) -> Bool`
    StrEndsWith,
    /// `List<T>.get(index) -> T`
    ListGet,
    /// `List<T>.contains(item) -> Bool`
    ListContains,
    /// `Num.abs() -> Num`
    NumAbs,
    /// `Num.floor() -> Num`
    NumFloor,
    /// `Num.ceil() -> Num`
    NumCeil,
    /// `Num.round() -> Num`
    NumRound,
}

impl ValueMethod {
    /// Every standard value method.
    pub const ALL: &'static [Self] = &[
        Self::StrSplit,
        Self::StrContains,
        Self::StrTrim,
        Self::StrStartsWith,
        Self::StrEndsWith,
        Self::ListGet,
        Self::ListContains,
        Self::NumAbs,
        Self::NumFloor,
        Self::NumCeil,
        Self::NumRound,
    ];

    /// Resolve a method by receiver kind and method name.
    #[inline]
    pub fn resolve(receiver: ValueReceiver, name: &str) -> Option<Self> {
        match (receiver, name) {
            (ValueReceiver::Str, "split") => Some(Self::StrSplit),
            (ValueReceiver::Str, "contains") => Some(Self::StrContains),
            (ValueReceiver::Str, "trim") => Some(Self::StrTrim),
            (ValueReceiver::Str, "starts_with") => Some(Self::StrStartsWith),
            (ValueReceiver::Str, "ends_with") => Some(Self::StrEndsWith),
            (ValueReceiver::List, "get") => Some(Self::ListGet),
            (ValueReceiver::List, "contains") => Some(Self::ListContains),
            (ValueReceiver::Num, "abs") => Some(Self::NumAbs),
            (ValueReceiver::Num, "floor") => Some(Self::NumFloor),
            (ValueReceiver::Num, "ceil") => Some(Self::NumCeil),
            (ValueReceiver::Num, "round") => Some(Self::NumRound),
            _ => None,
        }
    }

    /// Method names available on a given receiver kind (for completion/validation).
    #[inline]
    pub const fn names_for(receiver: ValueReceiver) -> &'static [&'static str] {
        match receiver {
            ValueReceiver::Str => &["split", "contains", "trim", "starts_with", "ends_with"],
            ValueReceiver::List => &["get", "contains"],
            ValueReceiver::Num => &["abs", "floor", "ceil", "round"],
            ValueReceiver::Vec2 | ValueReceiver::Vec3 => &[],
        }
    }

    /// Source method name.
    #[inline]
    pub const fn name(self) -> &'static str {
        match self {
            Self::StrSplit => "split",
            Self::StrContains | Self::ListContains => "contains",
            Self::StrTrim => "trim",
            Self::StrStartsWith => "starts_with",
            Self::StrEndsWith => "ends_with",
            Self::ListGet => "get",
            Self::NumAbs => "abs",
            Self::NumFloor => "floor",
            Self::NumCeil => "ceil",
            Self::NumRound => "round",
        }
    }

    /// Receiver kind that owns this method.
    #[inline]
    pub const fn receiver(self) -> ValueReceiver {
        match self {
            Self::StrSplit
            | Self::StrContains
            | Self::StrTrim
            | Self::StrStartsWith
            | Self::StrEndsWith => ValueReceiver::Str,
            Self::ListGet | Self::ListContains => ValueReceiver::List,
            Self::NumAbs | Self::NumFloor | Self::NumCeil | Self::NumRound => ValueReceiver::Num,
        }
    }

    /// Expected positional argument count (excluding receiver).
    #[inline]
    pub const fn arity(self) -> usize {
        match self {
            Self::StrTrim | Self::NumAbs | Self::NumFloor | Self::NumCeil | Self::NumRound => 0,
            Self::StrSplit
            | Self::StrContains
            | Self::StrStartsWith
            | Self::StrEndsWith
            | Self::ListGet
            | Self::ListContains => 1,
        }
    }

    /// Static return-type rule.
    pub fn return_rule(self) -> MethodReturn {
        match self {
            Self::StrSplit => MethodReturn::Fixed(CallableType::List(Box::new(CallableType::Str))),
            Self::StrTrim => MethodReturn::Fixed(CallableType::Str),
            Self::StrContains
            | Self::StrStartsWith
            | Self::StrEndsWith
            | Self::ListContains => MethodReturn::Fixed(CallableType::Bool),
            Self::ListGet => MethodReturn::ListElement,
            Self::NumAbs | Self::NumFloor | Self::NumCeil | Self::NumRound => {
                MethodReturn::Fixed(CallableType::Num)
            },
        }
    }
}

/// Standard read-only fields on built-in values (accessed without parentheses).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ValueField {
    /// `List.length -> Num`
    ListLength,
    /// `Str.length -> Num` (UTF-8 byte length)
    StrLength,
    /// `Str.char_count -> Num` (Unicode scalar count)
    StrCharCount,
    /// `Vec2.x` / `Vec3.x` -> `Num`
    VecX,
    /// `Vec2.y` / `Vec3.y` -> `Num`
    VecY,
    /// `Vec3.z` -> `Num`
    VecZ,
    /// `Vec2.azimuth_deg` / `Vec3.azimuth_deg` -> `Num`
    VecAzimuthDeg,
    /// `Vec2.pitch_deg` / `Vec3.pitch_deg` -> `Num`
    VecPitchDeg,
    /// `Vec2.distance` / `Vec3.distance` -> `Num`
    VecDistance,
}

impl ValueField {
    /// Resolve a read-only field by receiver kind and field name.
    #[inline]
    pub fn resolve(receiver: ValueReceiver, name: &str) -> Option<Self> {
        match (receiver, name) {
            (ValueReceiver::List, "length") => Some(Self::ListLength),
            (ValueReceiver::Str, "length") => Some(Self::StrLength),
            (ValueReceiver::Str, "char_count") => Some(Self::StrCharCount),
            (ValueReceiver::Vec2 | ValueReceiver::Vec3, "x") => Some(Self::VecX),
            (ValueReceiver::Vec2 | ValueReceiver::Vec3, "y") => Some(Self::VecY),
            (ValueReceiver::Vec3, "z") => Some(Self::VecZ),
            (ValueReceiver::Vec2 | ValueReceiver::Vec3, "azimuth_deg") => Some(Self::VecAzimuthDeg),
            (ValueReceiver::Vec2 | ValueReceiver::Vec3, "pitch_deg") => Some(Self::VecPitchDeg),
            (ValueReceiver::Vec2 | ValueReceiver::Vec3, "distance") => Some(Self::VecDistance),
            _ => None,
        }
    }

    /// Static return type of this field.
    #[inline]
    pub const fn return_type(self) -> CallableType {
        match self {
            Self::ListLength
            | Self::StrLength
            | Self::StrCharCount
            | Self::VecX
            | Self::VecY
            | Self::VecZ
            | Self::VecAzimuthDeg
            | Self::VecPitchDeg
            | Self::VecDistance => CallableType::Num,
        }
    }
}

/// Standard collection/sequence functions with polymorphic return-type inference.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum CollectionOp {
    /// `tabulate(count, function) -> List<Ret>`
    Tabulate,
    /// `list_map(list, function) -> List<Ret>`
    ListMap,
    /// `zip(left, right) -> List<Vec2 | Tuple<L, R>>`
    Zip,
    /// `scan(initial, list, function) -> List<Common(Init, Ret)>`
    Scan,
    /// `repeat(value, count) -> List<T>`
    Repeat,
    /// `list_slice(list, start?, end?) -> List<T>`
    ListSlice,
    /// `list_reverse(list) -> List<T>`
    ListReverse,
    /// `list_concat(left, right) -> List<Common(L, R)>`
    ListConcat,
    /// `list_push(list, item) -> List<Common(Elem, Item)>`
    ListPush,
    /// `list_set(list, index, value) -> List<Common(Elem, Val)>`
    ListSet,
    /// `list_swap(list, i, j) -> List<T>`
    ListSwap,
    /// `list_filter(list, predicate) -> List<T>`
    ListFilter,
    /// `list_reduce(initial, list, function) -> Common(Init, Ret)`
    ListReduce,
}

impl CollectionOp {
    /// Resolve a bare or `std::`-qualified polymorphic collection function name.
    #[inline]
    pub fn from_name(name: &str) -> Option<Self> {
        let bare = name.strip_prefix("std::").unwrap_or(name);
        match bare {
            "tabulate" => Some(Self::Tabulate),
            "list_map" => Some(Self::ListMap),
            "zip" => Some(Self::Zip),
            "scan" => Some(Self::Scan),
            "repeat" => Some(Self::Repeat),
            "list_slice" => Some(Self::ListSlice),
            "list_reverse" => Some(Self::ListReverse),
            "list_concat" => Some(Self::ListConcat),
            "list_push" => Some(Self::ListPush),
            "list_set" => Some(Self::ListSet),
            "list_swap" => Some(Self::ListSwap),
            "list_filter" => Some(Self::ListFilter),
            "list_reduce" => Some(Self::ListReduce),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn value_method_names_match_resolve() {
        for receiver in [
            ValueReceiver::Str,
            ValueReceiver::List,
            ValueReceiver::Num,
            ValueReceiver::Vec2,
            ValueReceiver::Vec3,
        ] {
            for &name in ValueMethod::names_for(receiver) {
                let resolved = ValueMethod::resolve(receiver, name)
                    .unwrap_or_else(|| panic!("missing method {receiver:?}.{name}"));
                assert_eq!(resolved.name(), name);
                assert_eq!(resolved.receiver(), receiver);
            }
        }
    }
}
