//! How the viewport shows the model: view settings, not part of the document.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Display {
    pub dimensions: bool,
    pub gizmo: bool,
    pub unit: Unit,
    /// Decimals of the dimension labels.
    pub decimals: usize,
    /// View changes (presets, framing) animate.
    pub animate: bool,
}

impl Default for Display {
    fn default() -> Self {
        Self {
            dimensions: true,
            gizmo: true,
            unit: Unit::Mm,
            decimals: 2,
            animate: true,
        }
    }
}

/// The unit lengths are shown and typed in. Model units are millimetres;
/// `length` converts one into the unit, `to_mm` back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Mm,
    Cm,
    In,
}

impl Unit {
    pub const ALL: [Self; 3] = [Self::Mm, Self::Cm, Self::In];

    pub fn length(self, mm: f64) -> f64 {
        mm / self.mm()
    }

    /// The model length of `value` in this unit.
    pub fn to_mm(self, value: f64) -> f64 {
        value * self.mm()
    }

    /// Millimetres per unit.
    fn mm(self) -> f64 {
        match self {
            Self::Mm => 1.0,
            Self::Cm => 10.0,
            Self::In => 25.4,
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
