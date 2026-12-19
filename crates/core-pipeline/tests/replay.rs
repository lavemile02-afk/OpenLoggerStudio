#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use core_model::{Channel, ChannelId, Column, Dataset, Instant, Origin, Quality, Series};
use core_pipeline::{ParamValue, PipelineError, Registry, StepError, StepRecord, run};

fn data() -> Dataset {
    Dataset {
        title: Some("made up".to_owned()),
        channels: vec![Channel {
            id: ChannelId(1),
            label: "Temperature".to_owned(),
            quantity: Some("temperature".to_owned()),
            unit: Some(core_units::CELSIUS.id.to_owned()),
            position_m: None,
            origin: Origin::Measured,
        }],
        series: vec![Series {
            times: vec![
                Instant::from_unix_micros(0),
                Instant::from_unix_micros(1_000_000),
                Instant::from_unix_micros(2_000_000),
            ],
            nominal_interval_s: Some(1.0),
            columns: vec![Column {
                channel: ChannelId(1),
                values: vec![0.0, 100.0, -7.0],
                flags: vec![Quality::Ok, Quality::Suspect, Quality::Missing],
            }],
        }],
        ..Dataset::default()
    }
}

fn convert(unit: &str) -> StepRecord {
    StepRecord {
        step: "convert_unit".to_owned(),
        version: 1,
        params: [
            ("channel".to_owned(), ParamValue::Integer(1)),
            ("unit".to_owned(), ParamValue::Text(unit.to_owned())),
        ]
        .into(),
    }
}

fn values(data: &Dataset) -> &[f64] {
    &data.series[0].columns[0].values
}

#[test]
fn an_empty_pipeline_leaves_the_data_identical() {
    assert_eq!(run(&[], &Registry::standard(), &data()).unwrap(), data());
}

#[test]
fn a_recorded_step_can_be_replayed_and_leaves_its_input() {
    let input = data();
    let records = [convert(core_units::FAHRENHEIT.id)];
    let registry = Registry::standard();
    let first = run(&records, &registry, &input).unwrap();
    assert_eq!(run(&records, &registry, &input).unwrap(), first);
    assert_eq!(input, data());

    assert!((values(&first)[0] - 32.0).abs() < 1e-9);
    assert!((values(&first)[1] - 212.0).abs() < 1e-9);
    // A missing value is not computed; flags are kept.
    assert_eq!(values(&first)[2], -7.0);
    assert_eq!(
        first.series[0].columns[0].flags,
        input.series[0].columns[0].flags
    );
    assert_eq!(
        first.channels[0].unit,
        Some(core_units::FAHRENHEIT.id.to_owned())
    );
    assert!(matches!(first.channels[0].origin, Origin::Derived { .. }));
}

#[test]
fn mistakes_name_the_step() {
    let registry = Registry::standard();
    let mut old = convert(core_units::KELVIN.id);
    old.version = 2;
    assert_eq!(
        run(&[old], &registry, &data()),
        Err(PipelineError::UnknownStep {
            step: "convert_unit".to_owned(),
            version: 2
        })
    );
    let records = [convert(core_units::KELVIN.id), convert("nothing")];
    assert_eq!(
        run(&records, &registry, &data()),
        Err(PipelineError::Step {
            position: 1,
            error: StepError::BadParam("unit")
        })
    );
    assert!(run(&[convert(core_units::PASCAL.id)], &registry, &data()).is_err());
}
