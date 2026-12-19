//! Command-line interface.

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use core_driver::store::read_package;
use driver_wasm::{ComponentDriver, Limits};
use engine::{Document, EngineError, ExportSettings, Format, Reader, Setting, Value, iso_time};

const USAGE: &str = "\
usage:
  openloggerstudio-cli open <file> --extension <driver.toml> [options]
  openloggerstudio-cli export <file> --extension <driver.toml> [-o <out>] [options]
  openloggerstudio-cli batch <file or folder>... --extension <driver.toml> -o <folder> [options]

Files are read by extensions; give --extension once for each. `open` describes
a data file. `export` writes it, next to the input unless -o says otherwise.
`batch` exports several files; a folder stands for the logger files its
extensions name. No existing file is ever replaced.

export options:
  --format <id>        csv (default), csv-semicolon, tsv, json, or a format of
                       the first extension

text file options:
  --utc-offset +HH:MM  time zone of a file that does not give it
  --date-order mdy|dmy|ymd
  --delimiter ,|;|tab|space
  --decimal .|,

exit status: 0 done, 1 a file failed, 2 wrong arguments";

#[derive(Default)]
struct Arguments {
    inputs: Vec<PathBuf>,
    output: Option<PathBuf>,
    extensions: Vec<PathBuf>,
    options: Vec<Setting>,
    format: Option<String>,
}

fn offset(text: &str) -> Option<i32> {
    let (sign, rest) = match text.split_at_checked(1)? {
        ("+", rest) => (1, rest),
        ("-", rest) => (-1, rest),
        _ => return None,
    };
    let (hours, minutes) = rest.split_once(':')?;
    let hours: i32 = hours.parse().ok().filter(|h| (0..=18).contains(h))?;
    let minutes: i32 = minutes.parse().ok().filter(|m| (0..60).contains(m))?;
    Some(sign * (hours * 3600 + minutes * 60))
}

fn parse(mut raw: impl Iterator<Item = std::ffi::OsString>) -> Result<Arguments, String> {
    let mut arguments = Arguments::default();
    while let Some(argument) = raw.next() {
        let Some(option) = argument
            .to_str()
            .filter(|text| text.starts_with('-') && text.len() > 1)
        else {
            arguments.inputs.push(argument.into());
            continue;
        };
        let value = raw.next().ok_or(format!("{option} needs a value"))?;
        if option == "-o" || option == "--output" {
            arguments.output = Some(value.into());
            continue;
        }
        if option == "--extension" {
            arguments.extensions.push(value.into());
            continue;
        }
        let value = value.to_str().unwrap_or_default();
        let wrong = || format!("wrong value for {option}: {value}");
        let text = |text: &str| Value::Text(text.to_owned());
        let (id, value) = match option {
            "--format" => {
                arguments.format = Some(value.to_owned());
                continue;
            }
            "--utc-offset" => {
                let seconds = offset(value).ok_or_else(wrong)?;
                ("utc-offset", Value::Integer(seconds.into()))
            }
            "--date-order" => match value {
                "mdy" | "dmy" | "ymd" => ("date-order", text(value)),
                _ => return Err(wrong()),
            },
            "--delimiter" => match value {
                "tab" => ("delimiter", text("\t")),
                "space" => ("delimiter", text(" ")),
                "," | ";" => ("delimiter", text(value)),
                _ => return Err(wrong()),
            },
            "--decimal" => match value {
                "." | "," => ("decimal", text(value)),
                _ => return Err(wrong()),
            },
            _ => return Err(format!("unknown option {option}")),
        };
        arguments.options.push(Setting {
            id: id.to_owned(),
            value,
        });
    }
    Ok(arguments)
}

/// Loads the extensions named on the command line.
fn readers(arguments: &Arguments) -> Result<Vec<Reader>, String> {
    arguments
        .extensions
        .iter()
        .map(|manifest| {
            let show = |error: String| format!("{}: {error}", manifest.display());
            let package = read_package(manifest).map_err(|error| show(error.to_string()))?;
            let driver = ComponentDriver::load(&package.as_extension(), Limits::default())
                .map_err(|error| show(error.to_string()))?;
            Ok(Reader::new(Arc::new(driver), &package.manifest))
        })
        .collect()
}

/// A neutral format by its name, or else one of the first extension.
fn settings(format: Option<&str>, readers: &[Reader]) -> ExportSettings {
    let Some(format) = format else {
        return ExportSettings::default();
    };
    if let Some(neutral) = Format::ALL.into_iter().find(|it| it.id() == format) {
        return ExportSettings::Neutral(neutral);
    }
    ExportSettings::Driver {
        driver: readers
            .first()
            .map_or_else(String::new, |it| it.driver.id().to_owned()),
        format: format.to_owned(),
    }
}
fn describe(document: &Document) -> String {
    let dataset = &document.dataset;
    let offset = dataset.time_basis.offset_seconds;
    let mut lines = vec![format!("file: {}", document.name)];
    let mut field = |name: &str, value: Option<&str>| {
        if let Some(value) = value {
            lines.push(format!("{name}: {value}"));
        }
    };
    field("title", dataset.title.as_deref());
    field("model", dataset.device.model.as_deref());
    field("serial number", dataset.device.serial.as_deref());
    let samples = dataset
        .series
        .first()
        .map_or(0, |series| series.times.len());
    lines.push(format!("samples: {samples}"));
    if let Some((first, last)) = engine::time_span(document) {
        let show = |instant| iso_time(instant, offset).unwrap_or_else(|error| error.to_string());
        lines.push(format!("first: {}", show(first)));
        lines.push(format!("last: {}", show(last)));
    }
    for channel in &dataset.channels {
        let unit = channel.unit.as_deref().map_or(String::new(), |unit| {
            format!(" [{}]", core_units::display(unit))
        });
        lines.push(format!("channel: {}{unit}", channel.label));
    }
    lines.push(format!("events: {}", dataset.events.len()));
    lines.join("\n")
}

/// A hint when an option would let the file be read.
fn explain(error: &EngineError) -> String {
    match error {
        EngineError::Driver(core_driver::contract::DriverError::InvalidData(problem))
            if problem.contains("UTC offset") =>
        {
            format!("{error} (use --utc-offset)")
        }
        _ => error.to_string(),
    }
}

/// `Ok(false)`: the command ran but a file failed.
fn run(command: &str, arguments: &Arguments) -> Result<bool, String> {
    let readers = readers(arguments)?;
    let settings = settings(arguments.format.as_deref(), &readers);
    if command == "batch" {
        let output = arguments.output.as_ref().ok_or("batch needs -o <folder>")?;
        if !output.is_dir() {
            return Err(format!("{} is not a folder", output.display()));
        }
        let inputs =
            engine::expand(&arguments.inputs, &readers).map_err(|error| error.to_string())?;
        if inputs.is_empty() {
            return Err("no file to export".to_owned());
        }
        let done = engine::batch(
            &inputs,
            output,
            &arguments.options,
            &readers,
            &settings,
            // Ctrl+C ends the program; files are written whole or not at all.
            &AtomicBool::new(false),
            |done, total, item| {
                let input = item.input.display();
                match &item.result {
                    Ok(_) => eprintln!("[{done}/{total}] {input}"),
                    Err(error) => eprintln!("[{done}/{total}] {input}: {}", explain(error)),
                }
                if let Some(warning) = &item.warning {
                    eprintln!("warning: {input}: {warning}");
                }
            },
        );
        let failed = done.iter().filter(|item| item.result.is_err()).count();
        println!("{} exported, {failed} failed", done.len() - failed);
        return Ok(failed == 0);
    }

    let [input] = arguments.inputs.as_slice() else {
        return Err(format!("{command} needs exactly one file"));
    };
    let result = engine::open(input, &arguments.options, &readers).and_then(|document| {
        if let Some(warning) = document.warning() {
            eprintln!("warning: {warning}");
        }
        if command == "open" {
            println!("{}", describe(&document));
            return Ok(());
        }
        let output = arguments
            .output
            .clone()
            .unwrap_or_else(|| input.with_extension(engine::extension(&document, &settings)));
        for path in engine::export_to(&document, &output, &settings)? {
            println!("{}", path.display());
        }
        Ok(())
    });
    if let Err(error) = &result {
        eprintln!("{}: {}", input.display(), explain(error));
    }
    Ok(result.is_ok())
}
fn main() -> ExitCode {
    let mut raw = std::env::args_os().skip(1);
    let command = raw.next().and_then(|command| command.into_string().ok());
    let result = match command.as_deref() {
        Some(command @ ("open" | "export" | "batch")) => {
            parse(raw).and_then(|arguments| run(command, &arguments))
        }
        Some("--help" | "-h" | "help") => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        _ => Err("expected open, export or batch".to_owned()),
    };
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(problem) => {
            eprintln!("openloggerstudio-cli: {problem}\n\n{USAGE}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offsets_and_options() {
        assert_eq!(offset("-04:00"), Some(-14_400));
        assert_eq!(offset("+05:30"), Some(19_800));
        for wrong in ["", "04:00", "+4", "+99:00", "é04:00"] {
            assert_eq!(offset(wrong), None, "{wrong}");
        }
        let parsed = parse(
            ["a", "-o", "b", "--delimiter", "tab", "--format", "tsv"]
                .map(Into::into)
                .into_iter(),
        )
        .unwrap();
        assert_eq!(parsed.options[0].value, Value::Text("\t".to_owned()));
        assert_eq!(parsed.output, Some("b".into()));
        assert_eq!(
            settings(parsed.format.as_deref(), &[]),
            ExportSettings::Neutral(Format::Tsv)
        );
        assert!(parse(["--delimiter"].map(Into::into).into_iter()).is_err());
        assert!(parse(["--what", "x"].map(Into::into).into_iter()).is_err());
    }
}
