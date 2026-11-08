//! Unit tests of the ADMS-19 container rules that need no container file: the places of the fields and the structure
//! findings of bytes that are not a stream (the rules on a whole container run in the integration tier).

use super::adms::{chain, check};
use super::Ctx;

#[test]
fn the_fixed_template_puts_the_fields_where_the_rules_report_them() {
    let s = Ctx::new().unwrap().spec;
    // the first byte of the library name text, behind the NRBF length prefix
    let lib = chain(
        s,
        &[
            "ftx1_adms.prefix.library",
            "ftx1_adms.library_record.library_name",
        ],
    )
    .unwrap()
        + 1;
    assert_eq!(lib, 23);
    assert_eq!(chain(s, &["ftx1_adms.prefix.model_code"]).unwrap(), 516);
    assert_eq!(chain(s, &["ftx1_adms.prefix.memory_usage"]).unwrap(), 522);
    assert!(chain(s, &["no.such.field"]).is_err());
}

#[test]
fn bytes_that_are_no_stream_end_the_check_with_a_structure_finding() {
    let mut ctx = Ctx::new().unwrap();
    // a record type the grammar does not accept, first byte
    check(&mut ctx, &[0xEE, 1, 2, 3]).unwrap();
    assert_eq!(ctx.findings.len(), 1);
    let f = &ctx.findings[0];
    assert_eq!((f.rule.as_str(), f.offset), ("adms_parse", Some(0)));
    assert!(ctx.fatal);
    // a stream that stops inside its first record
    let mut ctx = Ctx::new().unwrap();
    check(&mut ctx, &[0, 1, 0, 0, 0]).unwrap();
    assert_eq!(ctx.findings[0].rule, "adms_parse");
    assert_eq!(ctx.findings[0].region, "ftx1_adms.prefix");
}
