use crate::session::ModelId;
use smol_str::SmolStr;
use std::{fmt, sync::Arc};

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub enum ViewKey {
    Name(SmolStr),
    Child(Arc<ViewKey>, SmolStr),
    Indexed(SmolStr, u64),
    Index(u64),
    Model(ModelId),
    Pair(Arc<(ViewKey, ViewKey)>),
}

impl From<SmolStr> for ViewKey {
    fn from(value: SmolStr) -> Self {
        Self::Name(value)
    }
}
impl From<&str> for ViewKey {
    fn from(value: &str) -> Self {
        Self::Name(value.into())
    }
}
impl From<&SmolStr> for ViewKey {
    fn from(value: &SmolStr) -> Self {
        Self::Name(value.clone())
    }
}
impl From<String> for ViewKey {
    fn from(value: String) -> Self {
        Self::Name(value.into())
    }
}
impl From<ModelId> for ViewKey {
    fn from(value: ModelId) -> Self {
        Self::Model(value)
    }
}
impl From<usize> for ViewKey {
    fn from(value: usize) -> Self {
        Self::Index(value as u64)
    }
}
impl From<u64> for ViewKey {
    fn from(value: u64) -> Self {
        Self::Index(value)
    }
}
impl From<u32> for ViewKey {
    fn from(value: u32) -> Self {
        Self::Index(value.into())
    }
}
impl<A: Into<ViewKey>, B: Into<ViewKey>> From<(A, B)> for ViewKey {
    fn from((a, b): (A, B)) -> Self {
        Self::Pair(Arc::new((a.into(), b.into())))
    }
}

impl fmt::Display for ViewKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Name(name) => name.fmt(f),
            Self::Child(root, id) => write!(f, "{root}-{id}"),
            Self::Indexed(id, n) => write!(f, "{id}-{n}"),
            Self::Index(n) => n.fmt(f),
            Self::Model(id) => id.fmt(f),
            Self::Pair(pair) => write!(f, "{}-{}", pair.0, pair.1),
        }
    }
}
