//! Reads drawings and images into a [`Drawing`]: paths in millimetres, at the size the file
//! declares, with Y pointing up.
//!
//! - [`dxf`]: ASCII DXF (lines, arcs, circles, ellipses, polylines with bulges, splines, block
//!   inserts). A port of GORDIX Studio's `dxf-curves.js`, with `$INSUNITS` honoured.
//! - [`svg`]: SVG through `usvg` (every shape, transforms, `<use>`), at its physical size.
//! - [`raster`]: PNG / JPEG / WebP / BMP / GIF loading and outline tracing (draw.html's
//!   sub-pixel marching-squares tracer).
//! - [`import_auto`]: picks one of the above from the file name and the content.
//!
//! Importers never centre or rescale a drawing; that is `beltcam_core::Placement`'s job.
//! Problems that still let the file load (assumed units, unsupported entities, ignored text)
//! are returned as [`Diagnostic`]s in [`Drawing::diagnostics`]; files that cannot be read at
//! all return an [`ImportError`]. No input makes these functions panic or loop forever.

pub mod dxf;
mod error;
pub mod raster;
pub mod svg;
mod util;

use beltcam_core::{Diagnostic, Drawing};
use serde::{Deserialize, Serialize};

pub use dxf::DxfOptions;
pub use error::ImportError;
/// The `image` crate, re-exported so callers can build or inspect a [`image::GrayImage`].
pub use image;
pub use raster::{TraceOptions, TraceScale};
pub use svg::SvgOptions;

/// Options for every importer, so one value can be stored in the UI and passed to
/// [`import_auto`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImportOptions {
    /// Options for DXF files.
    pub dxf: DxfOptions,
    /// Options for SVG files.
    pub svg: SvgOptions,
    /// How bitmaps are turned into outlines.
    pub trace: TraceOptions,
}

/// The kinds of file beltcam can import.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FileFormat {
    /// AutoCAD DXF (ASCII).
    Dxf,
    /// SVG vector drawing.
    Svg,
    /// A bitmap (PNG, JPEG, WebP, BMP or GIF) to be traced.
    Raster,
}

/// Works out the file format from the content, falling back to the file name's extension.
///
/// The content wins when it is recognisable (an image signature, an `<svg` element, a DXF
/// `0 / SECTION` header), so a mis-named file still imports. Returns `None` when neither the
/// content nor the extension says what the file is.
pub fn detect_format(file_name: &str, bytes: &[u8]) -> Option<FileFormat> {
    sniff(bytes).or_else(|| format_from_extension(file_name))
}

/// Format implied by a file name's extension alone (case-insensitive).
pub fn format_from_extension(file_name: &str) -> Option<FileFormat> {
    let ext = file_name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase())?;
    match ext.as_str() {
        "dxf" => Some(FileFormat::Dxf),
        "svg" | "svgz" => Some(FileFormat::Svg),
        "png" | "jpg" | "jpeg" | "webp" | "bmp" | "gif" => Some(FileFormat::Raster),
        _ => None,
    }
}

fn sniff(bytes: &[u8]) -> Option<FileFormat> {
    if bytes.starts_with(&[0x1f, 0x8b]) {
        return Some(FileFormat::Svg); // gzip: only SVGZ is plausible here
    }
    if bytes.starts_with(dxf::BINARY_SENTINEL) {
        return Some(FileFormat::Dxf);
    }
    if image::guess_format(bytes).is_ok() {
        return Some(FileFormat::Raster);
    }
    let head = &bytes[..bytes.len().min(4096)];
    let text = String::from_utf8_lossy(head);
    let trimmed = text.trim_start_matches('\u{feff}').trim_start();
    if trimmed.starts_with('<') && (trimmed.contains("<svg") || trimmed.contains(":svg")) {
        return Some(FileFormat::Svg);
    }
    let mut lines = trimmed.lines().map(str::trim).filter(|l| !l.is_empty());
    match (lines.next(), lines.next()) {
        (Some("0"), Some(v)) if v.eq_ignore_ascii_case("SECTION") => Some(FileFormat::Dxf),
        (Some("999"), Some(_)) => Some(FileFormat::Dxf),
        _ => None,
    }
}

/// Imports any supported file: DXF, SVG, or a bitmap that is traced into outlines.
///
/// `file_name` is only used for its extension, when the content alone does not identify the
/// format. If the content and the extension disagree, the content is used and an
/// `import.format_mismatch` diagnostic says so.
pub fn import_auto(file_name: &str, bytes: &[u8], opts: &ImportOptions) -> Result<Drawing, ImportError> {
    let by_ext = format_from_extension(file_name);
    let format = detect_format(file_name, bytes).ok_or_else(|| ImportError::UnknownFormat(file_name.to_string()))?;
    let mut drawing = match format {
        FileFormat::Dxf => dxf::import(bytes, &opts.dxf)?,
        FileFormat::Svg => svg::import(bytes, &opts.svg)?,
        FileFormat::Raster => {
            let img = raster::load(bytes)?;
            raster::trace(&img, &opts.trace)
        }
    };
    if let Some(ext) = by_ext
        && ext != format
    {
        drawing.diagnostics.0.insert(
            0,
            Diagnostic::info(
                "import.format_mismatch",
                format!("The file name says {ext:?} but the content is {format:?}; read it as {format:?}."),
            )
            .arg("extension", format!("{ext:?}"))
            .arg("format", format!("{format:?}")),
        );
    }
    Ok(drawing)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_by_content_then_extension() {
        assert_eq!(detect_format("a.txt", b"0\nSECTION\n2\nHEADER\n"), Some(FileFormat::Dxf));
        assert_eq!(detect_format("a.txt", b"  0\r\nSECTION\r\n"), Some(FileFormat::Dxf));
        assert_eq!(detect_format("a", b"<?xml version=\"1.0\"?>\n<svg xmlns=\"x\"/>"), Some(FileFormat::Svg));
        assert_eq!(detect_format("a.dxf", b"\x89PNG\r\n\x1a\n...."), Some(FileFormat::Raster));
        assert_eq!(detect_format("A.DXF", b"hello"), Some(FileFormat::Dxf));
        assert_eq!(detect_format("photo.JPEG", b"hello"), Some(FileFormat::Raster));
        assert_eq!(detect_format("notes.txt", b"hello"), None);
        assert_eq!(detect_format("noext", b""), None);
    }

    #[test]
    fn import_auto_reports_mismatch_and_unknown() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10mm" height="10mm" viewBox="0 0 10 10"><rect width="5" height="5"/></svg>"#;
        let d = import_auto("drawing.dxf", svg, &ImportOptions::default()).unwrap();
        assert_eq!(d.paths.len(), 1);
        assert!(d.diagnostics.with_code("import.format_mismatch").next().is_some());
        assert!(matches!(
            import_auto("notes.txt", b"hello", &ImportOptions::default()),
            Err(ImportError::UnknownFormat(_))
        ));
    }

    #[test]
    fn options_roundtrip_json() {
        let o = ImportOptions::default();
        let s = serde_json::to_string(&o).unwrap();
        let back: ImportOptions = serde_json::from_str(&s).unwrap();
        assert_eq!(o, back);
        let partial: ImportOptions = serde_json::from_str(r#"{"dxf":{"tolerance":0.05}}"#).unwrap();
        assert_eq!(partial.dxf.tolerance, 0.05);
        assert_eq!(partial.svg, SvgOptions::default());
    }
}
