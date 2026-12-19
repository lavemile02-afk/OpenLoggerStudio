//! Example driver for the OLS platform trial: talks to a simulated logger
//! over the serial transport. See README.md for the protocol.
#![no_std]
extern crate alloc;

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;

wit_bindgen::generate!({
    path: "../../wit",
    world: "logger-driver",
});

use exports::openlogger::driver::driver::Guest;
use openlogger::driver::dataset::{Channel, Column, Quality, Sink};
use openlogger::driver::preview;
use openlogger::driver::transports::{File, Link, Serial};
use openlogger::driver::types::{
    Action, Blob, DeviceState, Error, ExportFormat, Field, Identity, Recording, Setting,
};

struct ExampleDriver;
export!(ExampleDriver);

const TIMEOUT_MS: u32 = 2000;

impl Guest for ExampleDriver {
    fn identify(device: Link<'_>) -> Result<Identity, Error> {
        let port = serial_port(device)?;
        let (line, _leftover) = request(port, "ID?", Vec::new())?;
        parse_identity(&line)
    }

    fn status(device: Link<'_>) -> Result<DeviceState, Error> {
        let port = serial_port(device)?;
        let (line, _leftover) = request(port, "STAT?", Vec::new())?;
        parse_status(&line)
    }

    fn download(device: Link<'_>) -> Result<Vec<Recording>, Error> {
        let port = serial_port(device)?;
        let (id_line, leftover) = request(port, "ID?", Vec::new())?;
        let identity = parse_identity(&id_line)?;
        let (header, mut leftover) = request(port, "READ?", leftover)?;
        let count: usize = header
            .strip_prefix("REC ")
            .and_then(|rest| rest.trim().parse().ok())
            .ok_or_else(|| Error::InvalidData("bad REC header".to_string()))?;
        let bytes = read_recording(port, count, &mut leftover)?;
        Ok(vec![Recording {
            device: identity,
            parts: vec![Blob {
                name: "recording.sim".to_string(),
                media_type: "application/octet-stream".to_string(),
                bytes,
            }],
            host_time_micros: openlogger::driver::host::now_micros(),
            device_time_micros: None,
        }])
    }

    fn launch_form(_device: Link<'_>) -> Result<Vec<Field>, Error> {
        Err(Error::Unsupported)
    }

    fn check_launch(_device: Link<'_>, _settings: Vec<Setting>) -> Result<String, Error> {
        Err(Error::Unsupported)
    }

    fn launch(_device: Link<'_>, _settings: Vec<Setting>) -> Result<(), Error> {
        Err(Error::Unsupported)
    }

    fn stop(_device: Link<'_>) -> Result<(), Error> {
        Err(Error::Unsupported)
    }

    fn actions(_device: Link<'_>) -> Result<Vec<Action>, Error> {
        Err(Error::Unsupported)
    }

    fn run_action(_device: Link<'_>, _id: String, _settings: Vec<Setting>) -> Result<(), Error> {
        Err(Error::Unsupported)
    }

    fn decode(sources: Vec<File>, _options: Vec<Setting>, output: &Sink) -> Result<(), Error> {
        if sources.is_empty() {
            return Err(Error::InvalidData("no sources".to_string()));
        }
        let mut identity = None;
        let mut samples = Samples::default();
        for source in &sources {
            let bytes = read_file(source)?;
            let text = String::from_utf8(bytes)
                .map_err(|_| Error::InvalidData("not utf-8".to_string()))?;
            let mut lines = text.lines();
            let header = lines
                .next()
                .ok_or_else(|| Error::InvalidData("empty recording".to_string()))?;
            let mut parts = header.split(' ');
            let _magic = parts.next();
            if let Some(serial) = parts.next() {
                identity = Some(Identity {
                    vendor: "simulated".to_string(),
                    model: None,
                    serial: Some(serial.to_string()),
                    firmware: None,
                });
            }
            for line in lines {
                samples.push(line)?;
            }
        }
        let device = identity.unwrap_or(Identity {
            vendor: "simulated".to_string(),
            model: None,
            serial: None,
            firmware: None,
        });
        output.device(&device);
        output.time_basis(None, None);
        output.channels(&samples.channels());
        output.samples(0, &samples.times, &samples.columns())?;
        Ok(())
    }

    fn export_formats(_sources: Vec<File>) -> Vec<ExportFormat> {
        Vec::new()
    }

    fn render(
        _format: String,
        _sources: Vec<File>,
        _options: Vec<Setting>,
    ) -> Result<Vec<u8>, Error> {
        Err(Error::Unsupported)
    }

    fn command(
        _name: String,
        _device: Option<Link<'_>>,
        _payload: String,
    ) -> Result<String, Error> {
        Err(Error::Unsupported)
    }
}

/// Extract the serial port from the device link; the example driver only
/// speaks the line protocol over serial.
fn serial_port<'a>(link: Link<'a>) -> Result<&'a Serial, Error> {
    match link {
        Link::SerialPort(port) => Ok(port),
        _ => Err(Error::Unsupported),
    }
}

/// Send one command line and read the answer line. Bytes past the newline
/// come back as the leftover: the device may send the line and the body
/// together, and the next read must see them.
fn request(port: &Serial, command: &str, prefix: Vec<u8>) -> Result<(String, Vec<u8>), Error> {
    let mut data = command.as_bytes().to_vec();
    data.push(b'\n');
    port.write(&data)?;
    read_line(port, prefix)
}

/// Read one answer line, starting from bytes already collected. Bytes past
/// the newline come back as the leftover for the next read.
fn read_line(port: &Serial, prefix: Vec<u8>) -> Result<(String, Vec<u8>), Error> {
    let mut collected = prefix;
    loop {
        if let Some(position) = collected.iter().position(|byte| *byte == b'\n') {
            let line = collected.drain(..=position).collect::<Vec<u8>>();
            let text = String::from_utf8(line[..line.len() - 1].to_vec())
                .map_err(|_| Error::InvalidData("answer is not utf-8".to_string()))?;
            return Ok((text, collected));
        }
        let chunk = port.read(256, TIMEOUT_MS)?;
        if chunk.is_empty() {
            return Err(Error::Timeout);
        }
        collected.extend_from_slice(&chunk);
    }
}

/// Reads the announced bytes, reporting progress and previewing the samples of
/// each complete line as it arrives.
fn read_recording(port: &Serial, count: usize, leftover: &mut Vec<u8>) -> Result<Vec<u8>, Error> {
    let mut collected: Vec<u8> = Vec::with_capacity(count);
    let take = leftover.len().min(count);
    collected.extend_from_slice(&leftover[..take]);
    leftover.drain(..take);
    let mut shown = 0;
    let mut announced = false;
    loop {
        preview_lines(&collected, &mut shown, &mut announced)?;
        if collected.len() >= count {
            return Ok(collected);
        }
        let want = (count - collected.len()).min(512);
        let chunk = port.read(want as u32, TIMEOUT_MS)?;
        if chunk.is_empty() {
            return Err(Error::Timeout);
        }
        collected.extend_from_slice(&chunk[..chunk.len().min(want)]);
        openlogger::driver::host::progress(collected.len() as u64, Some(count as u64));
    }
}

/// Previews the complete lines past `shown`, the header line apart.
fn preview_lines(data: &[u8], shown: &mut usize, announced: &mut bool) -> Result<(), Error> {
    let Some(end) = data[*shown..].iter().rposition(|byte| *byte == b'\n') else {
        return Ok(());
    };
    let text = core::str::from_utf8(&data[*shown..*shown + end])
        .map_err(|_| Error::InvalidData("not utf-8".to_string()))?;
    let mut samples = Samples::default();
    for line in text.lines().skip(usize::from(*shown == 0)) {
        samples.push(line)?;
    }
    *shown += end + 1;
    if !samples.times.is_empty() {
        if !*announced {
            preview::channels(&samples.channels());
            *announced = true;
        }
        preview::samples(0, &samples.times, &samples.columns());
    }
    Ok(())
}

/// Sample lines: a time, a level and, optionally, a temperature.
#[derive(Default)]
struct Samples {
    times: Vec<i64>,
    levels: Vec<f64>,
    temperatures: Vec<f64>,
}

impl Samples {
    fn push(&mut self, line: &str) -> Result<(), Error> {
        let bad = || Error::InvalidData(format!("bad sample line: {line}"));
        let mut parts = line.split(',').map(str::trim);
        let time = parts.next().and_then(|part| part.parse::<i64>().ok());
        let level = parts.next().and_then(|part| part.parse::<f64>().ok());
        self.times.push(time.ok_or_else(bad)?);
        self.levels.push(level.ok_or_else(bad)?);
        if let Some(part) = parts.next() {
            self.temperatures.push(part.parse().map_err(|_| bad())?);
        }
        if !self.temperatures.is_empty() && self.temperatures.len() != self.times.len() {
            return Err(bad());
        }
        Ok(())
    }

    fn channels(&self) -> Vec<Channel> {
        let channel = |id, label: &str, quantity: &str, unit: &str| Channel {
            id,
            label: label.to_string(),
            quantity: Some(quantity.to_string()),
            unit: unit.to_string(),
            position_m: None,
        };
        let mut channels = vec![channel(0, "Water level", "water-level", "m")];
        if !self.temperatures.is_empty() {
            channels.push(channel(1, "Temperature", "temperature", "\u{b0}C"));
        }
        channels
    }

    fn columns(&self) -> Vec<Column> {
        let column = |channel, values: &[f64]| Column {
            channel,
            values: values.to_vec(),
            quality_flags: vec![Quality::Ok; values.len()],
        };
        let mut columns = vec![column(0, &self.levels)];
        if !self.temperatures.is_empty() {
            columns.push(column(1, &self.temperatures));
        }
        columns
    }
}
fn read_file(source: &File) -> Result<Vec<u8>, Error> {
    let size = source.size();
    let mut collected: Vec<u8> = Vec::new();
    let mut offset: u64 = 0;
    let chunk: u32 = 64 * 1024;
    while offset < size {
        let length = ((size - offset).min(chunk as u64)) as u32;
        let part = source.read_at(offset, length)?;
        collected.extend_from_slice(&part);
        offset += length as u64;
    }
    Ok(collected)
}

fn parse_identity(line: &str) -> Result<Identity, Error> {
    let parts: Vec<&str> = line.split('|').collect();
    if parts.len() != 4 {
        return Err(Error::InvalidData(format!("bad identity line: {line}")));
    }
    Ok(Identity {
        vendor: parts[0].to_string(),
        model: Some(parts[1].to_string()),
        serial: Some(parts[2].to_string()),
        firmware: Some(parts[3].to_string()),
    })
}

fn parse_status(line: &str) -> Result<DeviceState, Error> {
    let parts: Vec<&str> = line.split('|').collect();
    if parts.len() != 4 {
        return Err(Error::InvalidData(format!("bad status line: {line}")));
    }
    let battery = parts[1]
        .strip_prefix("battery=")
        .and_then(|rest| rest.parse::<f64>().ok());
    let memory = parts[2]
        .strip_prefix("memory=")
        .and_then(|rest| rest.parse::<f64>().ok());
    Ok(DeviceState {
        state: parts[3].to_string(),
        battery_percent: battery,
        memory_used_percent: memory,
        live: Vec::new(),
    })
}
