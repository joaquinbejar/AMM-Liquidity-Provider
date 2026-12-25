//! The arguments of the binary. Nothing here uses the network.

use std::process::{Command, Output};

const POOL: &str = "Czfq3xZZDmsdGdUyrNLtRhGc47cXcZtLG4crryfu44zE";

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_clmm-lp-cli"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn it_prints_its_version() {
    let output = run(&["--version"]);
    assert!(output.status.success());
    let expected = concat!("clmm-lp-cli ", env!("CARGO_PKG_VERSION"), "\n");
    assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);
}

#[test]
fn every_command_has_help() {
    for command in ["market-data", "analyze", "backtest", "optimize", "db"] {
        assert!(run(&[command, "--help"]).status.success(), "{command}");
    }
}

#[test]
fn wrong_arguments_are_rejected() {
    let wrong: [&[&str]; 6] = [
        &[],
        &["analyze"],
        &["analyze", "--pool", POOL, "--days", "0"],
        &["market-data", "--pool", POOL, "--hours", "1"],
        &["backtest", "--pool", POOL, "--lower", "50"],
        &["optimize", "--pool", POOL, "--objective", "luck"],
    ];
    for args in wrong {
        // 2 is a problem with the arguments, and 1 any other error
        assert_eq!(run(args).status.code(), Some(2), "{args:?}");
    }
}
