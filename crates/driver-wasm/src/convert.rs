//! Between the generated contract types and their Rust mirror in `core-driver`.

use core_driver::contract as mirror;
use core_model::DeviceIdentity;

use crate::bindings::openlogger::driver::dataset as wit_dataset;
use crate::bindings::openlogger::driver::types as wit;

pub fn error_from(error: wit::Error) -> mirror::DriverError {
    match error {
        wit::Error::Unsupported => mirror::DriverError::Unsupported,
        wit::Error::Cancelled => mirror::DriverError::Cancelled,
        wit::Error::Timeout => mirror::DriverError::Timeout,
        wit::Error::Disconnected => mirror::DriverError::Disconnected,
        wit::Error::InvalidData(problem) => mirror::DriverError::InvalidData(problem),
        wit::Error::Other(problem) => mirror::DriverError::Other(problem),
    }
}

pub fn error_into(error: mirror::DriverError) -> wit::Error {
    match error {
        mirror::DriverError::Unsupported => wit::Error::Unsupported,
        mirror::DriverError::Cancelled => wit::Error::Cancelled,
        mirror::DriverError::Timeout => wit::Error::Timeout,
        mirror::DriverError::Disconnected => wit::Error::Disconnected,
        mirror::DriverError::InvalidData(problem) => wit::Error::InvalidData(problem),
        mirror::DriverError::Other(problem) => wit::Error::Other(problem),
    }
}

pub fn identity_from(value: wit::Identity) -> DeviceIdentity {
    DeviceIdentity {
        vendor: value.vendor,
        model: value.model,
        serial: value.serial,
        firmware: value.firmware,
    }
}

pub fn state_from(value: wit::DeviceState) -> mirror::DeviceState {
    mirror::DeviceState {
        state: value.state,
        battery_percent: value.battery_percent,
        memory_used_percent: value.memory_used_percent,
        live: value
            .live
            .into_iter()
            .map(|reading| mirror::Reading {
                label: reading.label,
                value: reading.value,
                unit: reading.unit,
            })
            .collect(),
    }
}

pub fn recording_from(value: wit::Recording) -> mirror::Recording {
    mirror::Recording {
        device: identity_from(value.device),
        parts: value
            .parts
            .into_iter()
            .map(|part| mirror::Blob {
                name: part.name,
                media_type: part.media_type,
                bytes: part.bytes,
            })
            .collect(),
        host_time_micros: value.host_time_micros,
        device_time_micros: value.device_time_micros,
    }
}

fn value_from(value: wit::Value) -> mirror::Value {
    match value {
        wit::Value::Boolean(it) => mirror::Value::Boolean(it),
        wit::Value::Integer(it) => mirror::Value::Integer(it),
        wit::Value::Number(it) => mirror::Value::Number(it),
        wit::Value::Text(it) => mirror::Value::Text(it),
        wit::Value::Instant(it) => mirror::Value::Instant(it),
    }
}

fn value_into(value: &mirror::Value) -> wit::Value {
    match value {
        mirror::Value::Boolean(it) => wit::Value::Boolean(*it),
        mirror::Value::Integer(it) => wit::Value::Integer(*it),
        mirror::Value::Number(it) => wit::Value::Number(*it),
        mirror::Value::Text(it) => wit::Value::Text(it.clone()),
        mirror::Value::Instant(it) => wit::Value::Instant(*it),
    }
}

pub fn settings_into(settings: &[mirror::Setting]) -> Vec<wit::Setting> {
    settings
        .iter()
        .map(|setting| wit::Setting {
            id: setting.id.clone(),
            value: value_into(&setting.value),
        })
        .collect()
}

pub fn field_from(value: wit::Field) -> mirror::Field {
    mirror::Field {
        id: value.id,
        label: value.label,
        kind: match value.kind {
            wit::FieldKind::Boolean => mirror::FieldKind::Boolean,
            wit::FieldKind::Integer => mirror::FieldKind::Integer,
            wit::FieldKind::Number => mirror::FieldKind::Number,
            wit::FieldKind::Text => mirror::FieldKind::Text,
            wit::FieldKind::Instant => mirror::FieldKind::Instant,
            wit::FieldKind::Choice(choices) => mirror::FieldKind::Choice(choices),
        },
        default_value: value.default_value.map(value_from),
        minimum: value.minimum,
        maximum: value.maximum,
        unit: value.unit,
        help: value.help,
    }
}

pub fn action_from(value: wit::Action) -> mirror::Action {
    mirror::Action {
        id: value.id,
        label: value.label,
        writes: value.writes,
        destructive: value.destructive,
        fields: value.fields.into_iter().map(field_from).collect(),
    }
}

pub fn export_format_from(value: wit::ExportFormat) -> mirror::ExportFormat {
    mirror::ExportFormat {
        id: value.id,
        label: value.label,
        file_extension: value.file_extension,
    }
}

pub fn channel_from(value: wit_dataset::Channel) -> mirror::ChannelInfo {
    mirror::ChannelInfo {
        id: value.id,
        label: value.label,
        quantity: value.quantity,
        unit: Some(value.unit),
        position_m: value.position_m,
    }
}

pub fn column_from(value: wit_dataset::Column) -> mirror::ColumnData {
    mirror::ColumnData {
        channel: value.channel,
        values: value.values,
        quality_flags: value
            .quality_flags
            .into_iter()
            .map(|flag| match flag {
                wit_dataset::Quality::Ok => mirror::QualityFlag::Ok,
                wit_dataset::Quality::Missing => mirror::QualityFlag::Missing,
                wit_dataset::Quality::OutOfRange => mirror::QualityFlag::OutOfRange,
                wit_dataset::Quality::Suspect => mirror::QualityFlag::Suspect,
                wit_dataset::Quality::Excluded => mirror::QualityFlag::Excluded,
            })
            .collect(),
    }
}

pub fn event_from(value: wit_dataset::Event) -> mirror::EventInfo {
    mirror::EventInfo {
        at_micros: value.at_micros,
        kind: value.kind,
        vendor_code: value.vendor_code,
        detail: value.detail,
    }
}
