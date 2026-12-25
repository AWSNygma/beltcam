//! One call that runs every check on a finished program: parse, lint and estimate.
//!
//! The app and the CLI call this on every program any generator produces (and on files the
//! user opens), so the preview, the diagnostics and the job time always describe the exact
//! text that will be saved.

use beltcam_core::{Bounds, Diagnostics, Severity};
use serde::{Deserialize, Serialize};

use crate::{Estimate, LintContext, Parsed, estimate_parsed, lint, parse};

/// Everything known about one program.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Analysis {
    /// The parsed program.
    pub parsed: Parsed,
    /// Generator diagnostics (if passed in), then parse diagnostics, then lint diagnostics,
    /// with exact duplicates removed.
    pub diagnostics: Diagnostics,
    /// Job time, as GORDIX Studio computes it and with acceleration.
    pub estimate: Estimate,
    /// XY bounds of moves that cut or burn.
    pub work_bounds: Bounds,
    /// Lowest and highest Z.
    pub z_range: Option<(f64, f64)>,
}

impl Analysis {
    /// True when any diagnostic is an error.
    pub fn has_errors(&self) -> bool {
        self.diagnostics.has_errors()
    }
    /// Number of diagnostics with this severity.
    pub fn count(&self, severity: Severity) -> usize {
        self.diagnostics.iter().filter(|d| d.severity == severity).count()
    }
}

/// Parses, lints and estimates `gcode`. `generator` holds diagnostics from the program's
/// generator so everything the user should see is in one list.
pub fn analyze(gcode: &str, ctx: &LintContext, generator: &Diagnostics) -> Analysis {
    let parsed = parse(gcode);
    let mut diagnostics = Diagnostics::new();
    for d in generator.iter().chain(parsed.diagnostics.iter()).cloned().chain(lint(&parsed, ctx)) {
        if !diagnostics.iter().any(|e| e == &d) {
            diagnostics.push(d);
        }
    }
    let estimate = estimate_parsed(&parsed, &ctx.limits);
    let work_bounds = parsed.toolpath.work_bounds();
    let z_range = parsed.toolpath.z_range();
    Analysis { parsed, diagnostics, estimate, work_bounds, z_range }
}

#[cfg(test)]
mod tests {
    use super::*;
    use beltcam_core::Diagnostic;

    #[test]
    fn combines_generator_parse_and_lint() {
        let gen_diags = Diagnostics(vec![Diagnostic::warning("gen.test", "from the generator")]);
        let ctx = LintContext::default();
        let a = analyze("G21\nG90\nG0 X0 Y0\nG1 Z-1 F300\nG1 X5000 Y0 F3000\nG0 Z2\n", &ctx, &gen_diags);
        assert!(a.diagnostics.with_code("gen.test").count() == 1);
        assert!(a.has_errors(), "a 5 m move must leave the working area: {:#?}", a.diagnostics);
        assert!(a.estimate.page.total_seconds > 0.0);
        assert!((a.work_bounds.max.x - 5000.0).abs() < 1e-9);
        assert_eq!(a.z_range, Some((-1.0, 2.0)));
    }
}
