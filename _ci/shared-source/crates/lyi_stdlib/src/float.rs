//! Finite IEEE-754 binary64 values with numeric equality and checked operations.
use std::fmt::Write as _;
use std::{
    cmp::Ordering,
    fmt,
    hash::{Hash, Hasher},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FloatError {
    NonFinite,
    DivisionByZero,
    InvalidFormat,
    OutOfRange,
}
impl fmt::Display for FloatError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::NonFinite => "floating-point result must be finite",
            Self::DivisionByZero => "floating-point division by zero",
            Self::InvalidFormat => "invalid floating-point text",
            Self::OutOfRange => "floating-point value is outside the conversion range",
        })
    }
}
impl std::error::Error for FloatError {}

#[derive(Clone, Copy)]
pub struct FiniteFloat(u64);
impl FiniteFloat {
    pub fn new(value: f64) -> Result<Self, FloatError> {
        if value.is_finite() {
            Ok(Self(value.to_bits()))
        } else {
            Err(FloatError::NonFinite)
        }
    }
    pub fn from_bits(bits: u64) -> Result<Self, FloatError> {
        Self::new(f64::from_bits(bits))
    }
    pub fn parse(text: &str) -> Result<Self, FloatError> {
        Self::new(text.parse::<f64>().map_err(|_| FloatError::InvalidFormat)?)
    }
    pub fn get(self) -> f64 {
        f64::from_bits(self.0)
    }
    pub const fn to_bits(self) -> u64 {
        self.0
    }
    pub fn checked_neg(self) -> Result<Self, FloatError> {
        Self::new(-self.get())
    }
    pub fn checked_add(self, other: Self) -> Result<Self, FloatError> {
        Self::new(self.get() + other.get())
    }
    pub fn checked_sub(self, other: Self) -> Result<Self, FloatError> {
        Self::new(self.get() - other.get())
    }
    pub fn checked_mul(self, other: Self) -> Result<Self, FloatError> {
        Self::new(self.get() * other.get())
    }
    pub fn checked_div(self, other: Self) -> Result<Self, FloatError> {
        if other.get() == 0.0 {
            return Err(FloatError::DivisionByZero);
        }
        Self::new(self.get() / other.get())
    }
}
impl PartialEq for FiniteFloat {
    fn eq(&self, other: &Self) -> bool {
        self.get() == other.get()
    }
}
impl Eq for FiniteFloat {}
impl PartialOrd for FiniteFloat {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for FiniteFloat {
    fn cmp(&self, other: &Self) -> Ordering {
        self.get()
            .partial_cmp(&other.get())
            .expect("finite floats have a total numeric order")
    }
}
impl Hash for FiniteFloat {
    fn hash<H: Hasher>(&self, hasher: &mut H) {
        if self.get() == 0.0 {
            0u64.hash(hasher)
        } else {
            self.0.hash(hasher)
        }
    }
}
impl fmt::Debug for FiniteFloat {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.get().fmt(formatter)
    }
}
impl fmt::Display for FiniteFloat {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&float_to_string(*self))
    }
}

pub fn float_from_string(text: &str) -> Result<FiniteFloat, FloatError> {
    FiniteFloat::parse(text)
}
pub fn float_to_string(value: FiniteFloat) -> String {
    let mut text = String::with_capacity(384);
    write!(&mut text, "{}", value.get()).expect("writing finite Float into String is infallible");
    if !text.contains('.') && !text.contains('e') && !text.contains('E') {
        text.push_str(".0");
    }
    text
}
pub fn int_to_float(value: i64) -> FiniteFloat {
    FiniteFloat::new(value as f64).expect("every i64 has a finite binary64 conversion")
}
pub fn float_to_int(value: FiniteFloat) -> Result<i64, FloatError> {
    let value = value.get();
    if !(-9223372036854775808.0..9223372036854775808.0).contains(&value) {
        return Err(FloatError::OutOfRange);
    }
    Ok(value.trunc() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn finite_numeric_zero_and_conversion_edges() {
        let positive = FiniteFloat::new(0.0).unwrap();
        let negative = FiniteFloat::new(-0.0).unwrap();
        assert_eq!(positive, negative);
        assert_eq!(
            std::collections::HashSet::from([positive, negative]).len(),
            1
        );
        assert_eq!(
            std::collections::BTreeSet::from([positive, negative]).len(),
            1
        );
        assert_ne!(positive.to_bits(), negative.to_bits());
        assert!(FiniteFloat::new(f64::NAN).is_err());
        assert!(FiniteFloat::parse("inf").is_err());
        assert_eq!(float_to_int(FiniteFloat::new(-1.9).unwrap()).unwrap(), -1);
        assert_eq!(float_to_int(int_to_float(i64::MIN)).unwrap(), i64::MIN);
        assert!(float_to_int(int_to_float(i64::MAX)).is_err());
        assert_eq!(float_to_string(negative), "-0.0");
        assert_eq!(
            positive.checked_div(negative),
            Err(FloatError::DivisionByZero)
        );
    }
}
