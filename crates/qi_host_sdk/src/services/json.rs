//! Strict generic JSON values, duplicate-key rejection and construction budgets.
use super::{check, ServiceError, ServiceLimits};
use crate::OperationLimits;
use serde::de::{DeserializeSeed, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Number, Value};
use std::fmt;

#[derive(Debug)]
pub struct JsonDocument {
    pub value: Value,
    pub nodes: usize,
}
struct State<'a> {
    limits: &'a ServiceLimits,
    control: &'a OperationLimits,
    nodes: usize,
    failure: Option<ServiceError>,
}
impl State<'_> {
    fn charge(&mut self, depth: usize) -> Result<(), ServiceError> {
        check(self.control)?;
        if depth > self.limits.max_json_depth {
            return Err(ServiceError::new(
                "JsonDepthExceeded",
                "JSON depth exceeds configured limit",
            ));
        }
        if self.nodes >= self.limits.max_json_nodes {
            return Err(ServiceError::new(
                "JsonNodesExceeded",
                "JSON nodes exceed configured limit",
            ));
        }
        self.nodes += 1;
        Ok(())
    }
}
struct Seed<'a, 'b> {
    state: &'a mut State<'b>,
    depth: usize,
}
impl<'de> DeserializeSeed<'de> for Seed<'_, '_> {
    type Value = Value;
    fn deserialize<D: serde::Deserializer<'de>>(self, deserializer: D) -> Result<Value, D::Error> {
        if let Err(error) = self.state.charge(self.depth) {
            self.state.failure = Some(error.clone());
            return Err(serde::de::Error::custom(error));
        }
        deserializer.deserialize_any(JsonVisitor {
            state: self.state,
            depth: self.depth,
        })
    }
}
struct JsonVisitor<'a, 'b> {
    state: &'a mut State<'b>,
    depth: usize,
}
impl<'de> Visitor<'de> for JsonVisitor<'_, '_> {
    type Value = Value;
    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a bounded JSON value")
    }
    fn visit_unit<E: serde::de::Error>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_bool<E: serde::de::Error>(self, value: bool) -> Result<Value, E> {
        Ok(Value::Bool(value))
    }
    fn visit_i64<E: serde::de::Error>(self, value: i64) -> Result<Value, E> {
        Ok(Value::Number(Number::from(value)))
    }
    fn visit_u64<E: serde::de::Error>(self, value: u64) -> Result<Value, E> {
        Ok(Value::Number(Number::from(value)))
    }
    fn visit_f64<E: serde::de::Error>(self, value: f64) -> Result<Value, E> {
        Number::from_f64(value)
            .map(Value::Number)
            .ok_or_else(|| E::custom("non-finite JSON number"))
    }
    fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<Value, E> {
        Ok(Value::String(value.to_owned()))
    }
    fn visit_string<E: serde::de::Error>(self, value: String) -> Result<Value, E> {
        Ok(Value::String(value))
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut array: A) -> Result<Value, A::Error> {
        let mut values = Vec::new();
        while let Some(value) = array.next_element_seed(Seed {
            state: &mut *self.state,
            depth: self.depth + 1,
        })? {
            values.push(value);
        }
        Ok(Value::Array(values))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut object: A) -> Result<Value, A::Error> {
        let mut values = Map::new();
        while let Some(key) = object.next_key::<String>()? {
            if values.contains_key(&key) {
                return Err(serde::de::Error::custom(format!(
                    "duplicate JSON key {key}"
                )));
            }
            let value = object.next_value_seed(Seed {
                state: &mut *self.state,
                depth: self.depth + 1,
            })?;
            values.insert(key, value);
        }
        Ok(Value::Object(values))
    }
}
pub fn parse(
    bytes: &[u8],
    limits: &ServiceLimits,
    control: &OperationLimits,
) -> Result<JsonDocument, ServiceError> {
    check(control)?;
    if bytes.len() > limits.max_bytes {
        return Err(ServiceError::new(
            "ByteLimitExceeded",
            "JSON input exceeds byte limit",
        ));
    }
    std::str::from_utf8(bytes)
        .map_err(|error| ServiceError::new("InvalidUtf8", error.to_string()))?;
    let mut state = State {
        limits,
        control,
        nodes: 0,
        failure: None,
    };
    let mut deserializer = serde_json::Deserializer::from_slice(bytes);
    let result = Seed {
        state: &mut state,
        depth: 1,
    }
    .deserialize(&mut deserializer)
    .and_then(|value| {
        deserializer.end()?;
        Ok(value)
    });
    check(control)?;
    if let Some(failure) = state.failure {
        return Err(failure);
    }
    let value = result.map_err(|error| {
        ServiceError::new(
            if error.to_string().contains("duplicate JSON key") {
                "DuplicateJsonKey"
            } else {
                "InvalidJson"
            },
            error.to_string(),
        )
    })?;
    Ok(JsonDocument {
        value,
        nodes: state.nodes,
    })
}

pub fn encode(
    value: &Value,
    limits: &ServiceLimits,
    control: &OperationLimits,
) -> Result<Vec<u8>, ServiceError> {
    let mut state = State {
        limits,
        control,
        nodes: 0,
        failure: None,
    };
    let mut pending = vec![(value, 1usize)];
    while let Some((value, depth)) = pending.pop() {
        state.charge(depth)?;
        let children = match value {
            Value::Array(values) => values.len(),
            Value::Object(values) => values.len(),
            _ => 0,
        };
        if children
            > limits
                .max_json_nodes
                .saturating_sub(state.nodes)
                .saturating_sub(pending.len())
        {
            return Err(ServiceError::new(
                "JsonNodesExceeded",
                "JSON output nodes exceed configured limit",
            ));
        }
        match value {
            Value::Array(values) => pending.extend(values.iter().map(|value| (value, depth + 1))),
            Value::Object(values) => {
                pending.extend(values.values().map(|value| (value, depth + 1)))
            }
            Value::String(text) if text.len() > limits.max_bytes => {
                return Err(ServiceError::new(
                    "ByteLimitExceeded",
                    "JSON string exceeds byte limit",
                ))
            }
            _ => {}
        }
    }
    struct Writer<'a> {
        bytes: Vec<u8>,
        limits: &'a ServiceLimits,
        control: &'a OperationLimits,
        exceeded: bool,
    }
    impl std::io::Write for Writer<'_> {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            check(self.control).map_err(std::io::Error::other)?;
            if bytes.len() > self.limits.max_bytes.saturating_sub(self.bytes.len()) {
                self.exceeded = true;
                return Err(std::io::Error::other("JSON output byte limit"));
            }
            self.bytes.extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut writer = Writer {
        bytes: Vec::new(),
        limits,
        control,
        exceeded: false,
    };
    let result = serde_json::to_writer(&mut writer, value);
    check(control)?;
    if writer.exceeded {
        return Err(ServiceError::new(
            "ByteLimitExceeded",
            "JSON output exceeds byte limit",
        ));
    }
    result.map_err(|error| ServiceError::new("JsonEncodingFailed", error.to_string()))?;
    Ok(writer.bytes)
}
