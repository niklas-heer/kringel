//! Test the same executable that Kipferl starts.
use std::process::Command;

fn host() -> Command {
    Command::new(env!("CARGO_BIN_EXE_kipferl-kringel"))
}

#[test]
fn command_arguments_and_streams() {
    let output = host()
        .args([
            "-c",
            "import sys\nprint(__name__, sys.argv)\nsys.stderr.write('note')",
            "two words",
            "-v",
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, b"__main__ ['-c', 'two words', '-v']\n");
    assert_eq!(output.stderr, b"note");
}

#[test]
fn exit_codes_and_errors_remain_distinct() {
    for (code, expected, message) in [
        ("import sys; sys.exit(7)", 7, ""),
        ("raise SystemExit('7')", 1, "7\n"),
        ("raise SystemExit()", 0, ""),
        ("raise SystemExit(None)", 0, ""),
        ("import missing_module", 1, "ModuleNotFoundError"),
        ("if :", 1, "SyntaxError"),
    ] {
        let out = host().args(["-c", code]).output().unwrap();
        assert_eq!(out.status.code(), Some(expected), "{out:?}");
        if message.is_empty() {
            assert!(out.stderr.is_empty(), "{out:?}");
        } else {
            assert!(
                String::from_utf8_lossy(&out.stderr).contains(message),
                "{out:?}"
            );
        }
    }
}

#[test]
fn check_syntax_does_not_run_the_file() {
    let file = "tests/script.py";
    let check = host()
        .args(["--check-syntax", "--", file])
        .output()
        .unwrap();
    assert!(
        check.status.success() && check.stdout.is_empty(),
        "{check:?}"
    );
    let out = host().args([file, "Ada"]).output().unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"tests/script.py Ada\n");
    assert!(
        !host()
            .args(["--check-syntax", file, "Cargo.toml"])
            .output()
            .unwrap()
            .status
            .success()
    );
}

#[test]
fn library_edge_cases() {
    let out = host().arg("tests/libraries.py").output().unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"library checks passed\n");
    assert_eq!(out.stderr, b"");
}

#[test]
fn cli_arguments_and_usage_errors() {
    let source = r"
import argparse
parser = argparse.ArgumentParser(description='Scale a number')
parser.add_argument('-s', '--scale', type=int, default='1')
parser.add_argument('value', type=int)
parser.add_argument('labels', nargs='*')
args = parser.parse_args()
print(args.scale * args.value, args.labels)
";
    let out = host()
        .args(["-c", source, "--scale=3", "-5", "--", "-x", "café"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, "-15 ['-x', 'café']\n".as_bytes());

    let out = host().args(["-c", source, "5"]).output().unwrap();
    assert_eq!(out.stdout, b"5 []\n");
    let help = host().args(["-c", source, "--help"]).output().unwrap();
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).contains("Scale a number"));
    for case in ["--unknown", "--scale", "bad"] {
        let out = host().args(["-c", source, case]).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{out:?}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("error:"));
    }
}
