mod go_printable;
mod quote;

use std::ffi::OsString;
use std::io::{self, Write};
use std::process::ExitCode;

const QUICK: &str = include_str!("help/quickHelp.txt");
const USAGE: &str = include_str!("help/usage.txt");

fn json_string(value: &str) -> String {
    // Go's encoding/json escapes HTML characters and JavaScript line separators.
    serde_json::to_string(value)
        .expect("strings serialize to JSON")
        .replace('&', "\\u0026")
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

fn dispatch(args: &[OsString], out: &mut impl Write, err: &mut impl Write) -> io::Result<u8> {
    let version = option_env!("POMAR_BUILD_VERSION").unwrap_or("0.0.0-dev");
    let source = option_env!("POMAR_BUILD_SOURCE").unwrap_or("unknown");
    let command = args.first().and_then(|arg| arg.to_str());
    if args.len() == 1 && matches!(command, Some("version" | "--version")) {
        writeln!(out, "pomar {version} (source {source})")?;
        return Ok(0);
    }
    if !args.is_empty() && !matches!(command, Some("help" | "-h" | "--help")) {
        writeln!(
            err,
            "pomar: unknown command {}; run pomar help",
            quote::argument(&args[0])
        )?;
        return Ok(2);
    }
    if args.len() > 2 {
        writeln!(
            err,
            "help: use pomar help [all|server|install|upgrade|-json]"
        )?;
        return Ok(2);
    }
    let topic = args
        .get(1)
        .map(|arg| arg.to_string_lossy())
        .unwrap_or_default();
    match topic.as_ref() {
        "" => write!(out, "{QUICK}")?,
        "all" => write!(out, "{QUICK}\n{USAGE}")?,
        "server" => out.write_all(include_bytes!("help/serverHelp.txt"))?,
        "install" => out.write_all(include_bytes!("help/installHelp.txt"))?,
        "upgrade" => out.write_all(include_bytes!("help/upgradeHelp.txt"))?,
        "json" | "-json" | "--json" => {
            out.write_all(include_bytes!("help/catalogue-prefix.txt"))?;
            writeln!(
                out,
                "  \"source\": {},\n  \"version\": {}\n}}",
                json_string(source),
                json_string(version)
            )?;
        }
        _ => {
            writeln!(
                err,
                "unknown help topic {}; use pomar help all",
                quote::argument(&args[1])
            )?;
            return Ok(2);
        }
    }
    Ok(0)
}

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    match dispatch(&args, &mut io::stdout().lock(), &mut io::stderr().lock()) {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            eprintln!("pomar: {error}");
            ExitCode::FAILURE
        }
    }
}
