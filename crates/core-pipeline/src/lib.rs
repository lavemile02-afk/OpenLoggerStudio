//! Recorded, non-destructive processing steps.
//!
//! A pipeline is a list of [`StepRecord`]: which step, which version, which parameters.
//! Running it never changes the input, so replaying the same records on the same data gives
//! the same result. This is a first skeleton with a single step; saving pipelines, undoing
//! and quality flags come later.

#![deny(clippy::indexing_slicing, clippy::arithmetic_side_effects)]

mod convert_unit;

use std::collections::BTreeMap;

use core_model::{Dataset, ModelError};

pub use convert_unit::ConvertUnit;

#[derive(Debug, Clone, PartialEq)]
pub enum ParamValue {
    Integer(i64),
    Number(f64),
    Text(String),
    Flag(bool),
}

pub type Params = BTreeMap<String, ParamValue>;

/// One application of a step, with everything needed to do it again.
#[derive(Debug, Clone, PartialEq)]
pub struct StepRecord {
    pub step: String,
    /// Version of the code of the step. A change of behaviour changes it.
    pub version: u32,
    pub params: Params,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepError {
    MissingParam(&'static str),
    BadParam(&'static str),
    /// The data does not allow the operation.
    NotApplicable(String),
}

impl std::fmt::Display for StepError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingParam(name) => write!(formatter, "parameter {name} is missing"),
            Self::BadParam(name) => write!(formatter, "parameter {name} is not valid"),
            Self::NotApplicable(why) => write!(formatter, "not applicable: {why}"),
        }
    }
}

impl std::error::Error for StepError {}

/// A kind of processing. It must depend only on its input and parameters.
pub trait Step: Sync {
    fn id(&self) -> &'static str;
    fn version(&self) -> u32;
    fn apply(&self, input: &Dataset, params: &Params) -> Result<Dataset, StepError>;
}

/// The steps a program knows.
pub struct Registry {
    steps: Vec<&'static dyn Step>,
}

impl Registry {
    pub fn new(steps: Vec<&'static dyn Step>) -> Self {
        Self { steps }
    }

    /// The steps of this crate.
    pub fn standard() -> Self {
        Self::new(vec![&ConvertUnit])
    }

    fn find(&self, record: &StepRecord) -> Option<&'static dyn Step> {
        self.steps
            .iter()
            .copied()
            .find(|step| step.id() == record.step && step.version() == record.version)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PipelineError {
    /// No step with this name and version: it is never replaced by another version.
    UnknownStep { step: String, version: u32 },
    /// `position` counts the records from 0.
    Step { position: usize, error: StepError },
    /// A step produced inconsistent data.
    Invalid { position: usize, error: ModelError },
}

impl std::fmt::Display for PipelineError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownStep { step, version } => {
                write!(formatter, "unknown step {step}, version {version}")
            }
            Self::Step { position, error } => write!(formatter, "step {position}: {error}"),
            Self::Invalid { position, error } => {
                write!(formatter, "step {position} gave invalid data: {error}")
            }
        }
    }
}

impl std::error::Error for PipelineError {}

/// Applies the records in order to a copy of `input`.
pub fn run(
    records: &[StepRecord],
    registry: &Registry,
    input: &Dataset,
) -> Result<Dataset, PipelineError> {
    let mut data = input.clone();
    for (position, record) in records.iter().enumerate() {
        let step = registry
            .find(record)
            .ok_or_else(|| PipelineError::UnknownStep {
                step: record.step.clone(),
                version: record.version,
            })?;
        data = step
            .apply(&data, &record.params)
            .map_err(|error| PipelineError::Step { position, error })?;
        data.validate()
            .map_err(|error| PipelineError::Invalid { position, error })?;
    }
    Ok(data)
}
