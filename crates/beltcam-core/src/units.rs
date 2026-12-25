//! Length units found in input files.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Units {
    Millimetre,
    Centimetre,
    Metre,
    Inch,
    Foot,
    /// PostScript point, 1/72 in.
    Point,
    /// CSS pixel, 1/96 in.
    Pixel,
}

impl Units {
    /// Millimetres per one of this unit.
    pub fn to_mm(self) -> f64 {
        match self {
            Units::Millimetre => 1.0,
            Units::Centimetre => 10.0,
            Units::Metre => 1000.0,
            Units::Inch => 25.4,
            Units::Foot => 304.8,
            Units::Point => 25.4 / 72.0,
            Units::Pixel => 25.4 / 96.0,
        }
    }

    /// Unit for a DXF `$INSUNITS` code, if it is a length unit beltcam understands.
    /// 0 (unitless) returns `None`: the caller decides and should tell the user.
    pub fn from_dxf_insunits(code: i32) -> Option<Units> {
        match code {
            1 => Some(Units::Inch),
            2 => Some(Units::Foot),
            4 => Some(Units::Millimetre),
            5 => Some(Units::Centimetre),
            6 => Some(Units::Metre),
            _ => None,
        }
    }

    /// Unit for an SVG/CSS length suffix (`"mm"`, `"in"`, `"px"`, ... or `""` for px).
    pub fn from_css_suffix(s: &str) -> Option<Units> {
        match s.trim().to_ascii_lowercase().as_str() {
            "mm" => Some(Units::Millimetre),
            "cm" => Some(Units::Centimetre),
            "m" => Some(Units::Metre),
            "in" => Some(Units::Inch),
            "pt" => Some(Units::Point),
            "px" | "" => Some(Units::Pixel),
            _ => None,
        }
    }

    pub fn symbol(self) -> &'static str {
        match self {
            Units::Millimetre => "mm",
            Units::Centimetre => "cm",
            Units::Metre => "m",
            Units::Inch => "in",
            Units::Foot => "ft",
            Units::Point => "pt",
            Units::Pixel => "px",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn factors() {
        assert_eq!(Units::Inch.to_mm(), 25.4);
        assert!((Units::Pixel.to_mm() - 0.264_583_333).abs() < 1e-9);
        assert_eq!(Units::from_dxf_insunits(1), Some(Units::Inch));
        assert_eq!(Units::from_dxf_insunits(0), None);
        assert_eq!(Units::from_css_suffix("MM"), Some(Units::Millimetre));
        assert_eq!(Units::from_css_suffix(""), Some(Units::Pixel));
        assert_eq!(Units::from_css_suffix("%"), None);
    }
}
