//! Shows a channel in another unit of the same quantity.

use core_model::{ChannelId, Dataset, Origin, Quality};

use crate::{ParamValue, Params, Step, StepError};

const ID: &str = "convert_unit";

/// Parameters: `channel` (integer) and `unit` (identifier of a unit of `core-units`).
pub struct ConvertUnit;

impl Step for ConvertUnit {
    fn id(&self) -> &'static str {
        ID
    }

    fn version(&self) -> u32 {
        1
    }

    fn apply(&self, input: &Dataset, params: &Params) -> Result<Dataset, StepError> {
        let channel = match params.get("channel") {
            Some(ParamValue::Integer(number)) => u32::try_from(*number)
                .map(ChannelId)
                .map_err(|_| StepError::BadParam("channel"))?,
            Some(_) => return Err(StepError::BadParam("channel")),
            None => return Err(StepError::MissingParam("channel")),
        };
        let target = match params.get("unit") {
            Some(ParamValue::Text(name)) => {
                core_units::by_id(name).ok_or(StepError::BadParam("unit"))?
            }
            Some(_) => return Err(StepError::BadParam("unit")),
            None => return Err(StepError::MissingParam("unit")),
        };

        let mut output = input.clone();
        let described = output
            .channels
            .iter_mut()
            .find(|described| described.id == channel)
            .ok_or_else(|| StepError::NotApplicable("no such channel".to_owned()))?;
        let source = described
            .unit
            .as_deref()
            .and_then(core_units::by_id)
            .ok_or_else(|| {
                StepError::NotApplicable("the channel has no unit the core can convert".to_owned())
            })?;
        if source.dimension != target.dimension {
            return Err(StepError::NotApplicable(
                "the unit measures something else".to_owned(),
            ));
        }
        described.unit = Some(target.id.to_owned());
        described.origin = Origin::Derived {
            step: ID.to_owned(),
        };

        let columns = output
            .series
            .iter_mut()
            .flat_map(|series| series.columns.iter_mut())
            .filter(|column| column.channel == channel);
        for column in columns {
            for (value, flag) in column.values.iter_mut().zip(&column.flags) {
                if *flag != Quality::Missing {
                    *value = core_units::convert(*value, source, target)
                        .map_err(|error| StepError::NotApplicable(error.to_string()))?;
                }
            }
        }
        Ok(output)
    }
}
