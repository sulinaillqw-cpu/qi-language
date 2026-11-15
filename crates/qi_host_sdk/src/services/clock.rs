//! RFC3339 parsing, UTC timestamps, fixed offsets and calendar-safe arithmetic.
use super::{check, ServiceError};
use crate::OperationLimits;
use chrono::{DateTime, FixedOffset, SecondsFormat, TimeDelta, Utc};

pub fn now_utc(control: &OperationLimits) -> Result<DateTime<Utc>, ServiceError> {
    check(control)?;
    Ok(Utc::now())
}
pub fn parse_rfc3339(text: &str) -> Result<DateTime<FixedOffset>, ServiceError> {
    if text.len() > 128 {
        return Err(ServiceError::new(
            "InvalidDateTime",
            "RFC3339 input exceeds 128 bytes",
        ));
    }
    DateTime::parse_from_rfc3339(text)
        .map_err(|error| ServiceError::new("InvalidDateTime", error.to_string()))
}
pub fn from_unix_millis(milliseconds: i64) -> Result<DateTime<Utc>, ServiceError> {
    DateTime::from_timestamp_millis(milliseconds).ok_or_else(|| {
        ServiceError::new(
            "DateTimeOutOfRange",
            "timestamp outside supported Gregorian range",
        )
    })
}
pub fn format_rfc3339(value: &DateTime<FixedOffset>) -> String {
    value.to_rfc3339_opts(SecondsFormat::AutoSi, false)
}
pub fn add_millis(
    value: &DateTime<FixedOffset>,
    milliseconds: i64,
) -> Result<DateTime<FixedOffset>, ServiceError> {
    value
        .checked_add_signed(TimeDelta::milliseconds(milliseconds))
        .ok_or_else(|| {
            ServiceError::new(
                "DateTimeOutOfRange",
                "date arithmetic exceeded supported Gregorian range",
            )
        })
}
