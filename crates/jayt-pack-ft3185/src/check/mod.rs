//! The check rules of the pack: the structural rules of the three formats (`ft3185_image_*`, `ft3185_rt_*`,
//! `ft3185_wire_*` of `check.json`) and the kit's generic byte accounting on the radio image, wherever it lies (a
//! bare file, inside the RT document, reassembled from the frames of a clone stream).
//!
//! Every finding takes its code, severity and `fatal` flag from the rule of `check.json` it names.

mod image;
mod rt;
mod wire;

use rigpack_codec::check::accounting::{account, spec_regions, Mount};
use rigpack_codec::check::view::View;
use rigpack_codec::{CheckRule, Ctx, Finding};

use crate::detect::{IMAGE, RT, WIRE};

/// The rules of the pack, one per format; each runs the rules of its format in the order of `check.json`.
pub fn rules() -> &'static [&'static dyn CheckRule] {
    &[&ImageRule, &RtRule, &WireRule]
}

struct ImageRule;
struct RtRule;
struct WireRule;

macro_rules! format_rule {
    ($ty:ident, $key:expr, $format:expr, $run:path) => {
        impl CheckRule for $ty {
            fn key(&self) -> &'static str {
                $key
            }

            fn code(&self) -> &'static str {
                "structure"
            }

            fn formats(&self) -> &'static [&'static str] {
                &[$format]
            }

            fn run(&self, ctx: &Ctx) -> Vec<Finding> {
                let mut out = Out::new(ctx);
                if let Err(e) = $run(&mut out, ctx.bytes) {
                    out.note_error(&e);
                }
                out.findings
            }
        }
    };
}

format_rule!(ImageRule, "ft3185_image_size", IMAGE, image::check);
format_rule!(RtRule, "ft3185_rt_layout", RT, rt::check);
format_rule!(WireRule, "ft3185_wire_start", WIRE, wire::check);

/// The findings of one run, built from the rules of `check.json`.
pub(crate) struct Out<'a, 'b> {
    pub ctx: &'a Ctx<'b>,
    pub findings: Vec<Finding>,
}

impl<'a, 'b> Out<'a, 'b> {
    pub(crate) fn new(ctx: &'a Ctx<'b>) -> Self {
        Out {
            ctx,
            findings: Vec::new(),
        }
    }

    /// A finding of the rule `rule` of `check.json`; one that the table lacks is dropped.
    pub fn emit(
        &mut self,
        rule: &str,
        offset: Option<usize>,
        region: &str,
        message: impl Into<String>,
        path: Option<String>,
    ) {
        if let Some(f) = self.ctx.finding(rule, offset, region, message) {
            self.findings.push(match path {
                Some(p) => f.with_path(p),
                None => f,
            });
        }
    }

    /// A pack defect (a rule that cannot read its spec) is reported as a structure finding of the spec check.
    pub(crate) fn note_error(&mut self, e: &rigpack_codec::Error) {
        self.findings.push(Finding::new(
            "structure",
            rigpack_codec::Severity::Error,
            "spec",
            None,
            self.ctx
                .detected
                .map(|d| d.format.clone())
                .unwrap_or_default(),
            e.to_string(),
        ));
    }

    /// The generic byte accounting of the image of `mount`, seen through `view`: only findings whose offset maps to
    /// the file are reported (the offset is the file offset).
    pub fn account(&mut self, view: &View, mount: &Mount) {
        let regions = spec_regions(self.ctx.spec, mount);
        let inner = Ctx {
            spec: self.ctx.spec,
            codec: self.ctx.codec,
            bytes: view.data,
            detected: self.ctx.detected,
            document: None,
            format: None,
        };
        for mut f in account(&inner, mount, &regions) {
            if let Some(local) = f.offset {
                match view.file_offset(local) {
                    Some(file) => f.offset = Some(file),
                    None => continue,
                }
            }
            self.findings.push(f);
        }
    }
}

/// Stored integer(s) of a field: one per element of a counted field. `None` for types without a stored integer.
pub(crate) fn raw_values(f: &crate::spec::Field, b: &[u8]) -> Vec<(usize, i64)> {
    let n = match f.count {
        Some(n) if n > 1 && f.ty != "bitmap" && f.ty != "bytes" => n,
        _ => 1,
    };
    let each = f.size / n;
    (0..n)
        .filter_map(|i| {
            let slice = b.get(i * each..(i + 1) * each)?;
            let v = rigpack_codec::format::walker::stored_int(f, slice)
                .ok()
                .flatten()?;
            Some((i * each, i64::try_from(v).ok()?))
        })
        .collect()
}

/// Sum of `bytes` modulo 256.
pub(crate) fn sum8(bytes: &[u8]) -> u8 {
    rigpack_codec::check::sum8(bytes)
}
