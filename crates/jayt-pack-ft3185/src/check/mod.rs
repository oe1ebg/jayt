//! The check rules of the pack: the structural rules of the image format (`ft3185_image_*` of `check.json`) and the
//! kit's generic byte accounting on the radio image.
//!
//! Every finding takes its code, severity and `fatal` flag from the rule of `check.json` it names.

mod image;

use rigpack_codec::check::accounting::{account, record_stride, spec_regions, Mount};
use rigpack_codec::check::view::View;
use rigpack_codec::{CheckRule, Ctx, Finding};

use crate::detect::IMAGE;
use crate::spec::{Region, Spec};

/// The rules of the pack, one per format; each runs the rules of its format in the order of `check.json`.
pub fn rules() -> &'static [&'static dyn CheckRule] {
    &[&ImageRule]
}

struct ImageRule;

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

    /// A `value` finding for a stored 0 in a field whose range starts above 0. The spec of the format reads such a
    /// 0 as "not set", so it is no finding (the kit reports it, see kit finding K1 of `SPEC.notes.md`).
    fn not_set_zero(&self, f: &Finding) -> bool {
        if f.code != "value" {
            return false;
        }
        let Some((key, shown)) = f
            .message
            .strip_suffix(" is outside its range")
            .and_then(|m| m.split_once(": "))
        else {
            return false;
        };
        shown == "0"
            && self
                .ctx
                .spec
                .field(key)
                .and_then(|fd| fd.range.as_ref())
                .and_then(|r| r.get("min"))
                .and_then(serde_json::Value::as_f64)
                .is_some_and(|min| min > 0.0)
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
        let derived = derived_spans(self.ctx.spec, mount, &regions);
        for mut f in account(&inner, mount, &regions) {
            if self.not_set_zero(&f) || covered_by_derived(&f, &derived) {
                continue;
            }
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

/// `(region, start, end)` of the bytes (local to the view) that a derived field covers through an undecoded range
/// placed by `field`.
fn derived_spans(spec: &Spec, m: &Mount, regions: &[Region]) -> Vec<(String, usize, usize)> {
    let mut out = Vec::new();
    for u in spec
        .undecoded
        .iter()
        .filter(|u| u.format == m.format && u.layouts.iter().any(|l| l == m.layout))
    {
        let Some(f) = u.field.as_deref().and_then(|k| spec.field(k)) else {
            continue;
        };
        if !f.derived {
            continue;
        }
        for r in regions
            .iter()
            .filter(|r| r.record.as_deref() == Some(&f.record))
        {
            let Some(stride) = record_stride(spec, r) else {
                continue;
            };
            for i in 0..r.count.unwrap_or(1) {
                let at = m.base + r.offset + i * stride + f.offset;
                out.push((r.key.clone(), at, at + f.size));
            }
        }
    }
    out
}

/// A `known-undecoded` finding inside the bytes of a derived field: the field is left out of the checks.
fn covered_by_derived(f: &Finding, derived: &[(String, usize, usize)]) -> bool {
    f.code == "known-undecoded"
        && f.offset.is_some_and(|o| {
            derived
                .iter()
                .any(|(r, a, b)| *r == f.region && (*a..*b).contains(&o))
        })
}
