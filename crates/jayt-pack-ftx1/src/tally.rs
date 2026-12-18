//! The outcome of the parity comparison of one file, and their count. The unit tests and the integration tier
//! (`tests/integration`, by `#[path]`) use it.

/// What the comparison of one file did.
#[derive(Debug, PartialEq)]
pub(crate) enum Outcome {
    /// Every step ran and gave the same result.
    Compared,
    /// Both paths refuse the file.
    BothRefuse,
    Difference(String),
    /// The comparison did not run all its steps.
    Skipped,
}

/// The number of compared files and of files that both paths refuse; any other outcome, and a refusal without a fatal
/// jayt finding, is a failure. Each entry is `(name, outcome, jayt has a fatal finding)`.
pub(crate) fn tally(results: &[(String, Outcome, bool)]) -> Result<(usize, usize), String> {
    let (mut compared, mut refused) = (0, 0);
    let mut failures = Vec::new();
    for (name, outcome, fatal) in results {
        match outcome {
            Outcome::Compared => compared += 1,
            Outcome::BothRefuse if *fatal => {
                println!("{name}: both paths refuse");
                refused += 1;
            }
            Outcome::BothRefuse => {
                failures.push(format!("{name}: both refuse without a fatal finding"));
            }
            Outcome::Difference(d) => failures.push(format!("{name}: {d}")),
            Outcome::Skipped => failures.push(format!("{name}: not compared")),
        }
    }
    if failures.is_empty() {
        Ok((compared, refused))
    } else {
        Err(failures.join("\n"))
    }
}

#[test]
fn a_skipped_file_and_an_unexplained_refusal_fail() {
    let one = |o: Outcome, fatal: bool| tally(&[("x".to_owned(), o, fatal)]);
    assert_eq!(one(Outcome::Compared, false), Ok((1, 0)));
    assert_eq!(one(Outcome::BothRefuse, true), Ok((0, 1)));
    assert!(one(Outcome::BothRefuse, false).is_err());
    assert!(one(Outcome::Skipped, true).is_err());
    assert!(one(Outcome::Difference("d".into()), true).is_err());
}
