//! How the viewport shows the model: view settings, not part of the document.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Display {
    pub dimensions: bool,
    pub gizmo: bool,
    pub unit: Unit,
    /// Decimals of the dimension labels.
    pub decimals: usize,
}

impl Default for Display {
    fn default() -> Self {
        Self {
            dimensions: true,
            gizmo: true,
            unit: Unit::Mm,
            decimals: 2,
        }
    }
}

/// The unit lengths are shown in. Model units are millimetres; `length`
/// converts one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Mm,
    Cm,
    In,
}

impl Unit {
    pub const ALL: [Self; 3] = [Self::Mm, Self::Cm, Self::In];

    pub fn length(self, mm: f64) -> f64 {
        match self {
            Self::Mm => mm,
            Self::Cm => mm / 10.0,
            Self::In => mm / 25.4,
        }
    }

    pub fn symbol(self) -> &'static str {
        match self {
            Self::Mm => "mm",
            Self::Cm => "cm",
            Self::In => "in",
        }
    }
}
