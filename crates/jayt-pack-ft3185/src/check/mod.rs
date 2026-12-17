//! The check rules of the pack: the structural rules of its formats (`ft3185_image_*`, `ft3185_rt_*` and
//! `ft3185_wire_*` of `check.json`) and the kit's generic byte accounting on the RT document and on the radio image.
//!
//! Every finding takes its code, severity and `fatal` flag from the rule of `check.json` it names.

mod image;
pub(crate) mod regions;
mod rt;
mod wire;

use rigpack_codec::check::accounting::{account, Mount};
use rigpack_codec::check::view::View;
use rigpack_codec::{CheckRule, Ctx, Finding};
use rigpack_spec::Region;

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

    /// The generic byte accounting of the image of `mount` with the run-time `regions`, seen through `view`: only
    /// findings whose offset maps to the file are reported (the offset is the file offset).
    pub fn account(&mut self, view: &View, mount: &Mount, regions: &[Region]) {
        let inner = Ctx {
            spec: self.ctx.spec,
            codec: self.ctx.codec,
            bytes: view.data,
            detected: self.ctx.detected,
            document: None,
            format: None,
        };
        for mut f in account(&inner, mount, regions) {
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
