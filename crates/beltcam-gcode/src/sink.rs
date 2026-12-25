//! Collects diagnostics, folding repeats of the same problem into one entry so a huge file
//! with the same issue on every line gives one message, not millions.

use beltcam_core::{Diagnostic, Diagnostics};
use std::collections::BTreeMap;

#[derive(Default)]
pub(crate) struct Sink {
    entries: Vec<(Diagnostic, usize)>,
    index: BTreeMap<(String, String), usize>,
}

impl Sink {
    /// Records a problem. Only the first diagnostic for each `(code, key)` is kept; later ones
    /// only raise its count. `make` runs only for the first.
    pub fn report(&mut self, code: &str, key: &str, make: impl FnOnce() -> Diagnostic) {
        let k = (code.to_string(), key.to_string());
        if let Some(&i) = self.index.get(&k) {
            if let Some(e) = self.entries.get_mut(i) {
                e.1 += 1;
            }
            return;
        }
        self.index.insert(k, self.entries.len());
        self.entries.push((make(), 1));
    }

    pub fn finish(self) -> Diagnostics {
        let mut out = Diagnostics::new();
        for (mut d, count) in self.entries {
            if count > 1 {
                d.message = format!("{} ({count} times in total)", d.message);
                d = d.arg("count", count);
            }
            out.push(d);
        }
        out
    }
}
