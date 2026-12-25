//! Errors for files that cannot be imported at all.

/// Why a file could not be imported. Files that load with problems return a `Drawing` with
/// diagnostics instead.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ImportError {
    /// Neither the content nor the file name's extension is a supported format.
    #[error("unsupported file type: {0}")]
    UnknownFormat(String),
    /// The bytes are not an ASCII DXF file (no `0 / SECTION` or entity records found).
    #[error("not a DXF file")]
    NotDxf,
    /// Binary DXF is not supported.
    #[error("binary DXF is not supported; save the drawing as ASCII DXF")]
    BinaryDxf,
    /// The SVG could not be parsed (not XML, truncated, not an `<svg>` document, ...).
    #[error("cannot read the SVG: {0}")]
    Svg(String),
    /// The image could not be decoded (corrupt, truncated, unsupported format or too large).
    #[error("cannot read the image: {0}")]
    Image(String),
}

impl ImportError {
    /// Stable code the UI uses to look up a translated message.
    pub fn code(&self) -> &'static str {
        match self {
            ImportError::UnknownFormat(_) => "import.unknown_format",
            ImportError::NotDxf => "import.dxf.not_dxf",
            ImportError::BinaryDxf => "import.dxf.binary",
            ImportError::Svg(_) => "import.svg.invalid",
            ImportError::Image(_) => "import.raster.invalid",
        }
    }
}
