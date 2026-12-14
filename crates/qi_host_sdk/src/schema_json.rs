//! Generic, budget-enforced JSON <-> CheckedValue codec driven by `lyi_hir::Schema`.
use std::fmt;

use lyi_diagnostics::{SourceId, Span};
use lyi_hir::{
    schema::{ListTypeId, RawDeclKind, RawListElement, RawType, Schema, SchemaTypeId},
    FiniteFloat, Type,
};
use lyi_vm::{CheckedValue, ValueContext, ValueError};
use serde_json::{Map, Number, Value};

use crate::limits::{checkpoint, OperationLimits};
use crate::services::ServiceLimits;

const MAX_CODEC_DEPTH: usize = 64;

#[derive(Debug)]
pub enum JsonSchemaError {
    Value(ValueError),
    Codec(String),
}

impl From<ValueError> for JsonSchemaError {
    fn from(error: ValueError) -> Self {
        Self::Value(error)
    }
}

impl fmt::Display for JsonSchemaError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Value(error) => error.fmt(formatter),
            Self::Codec(message) => formatter.write_str(message),
        }
    }
}

pub fn describe_type(schema: Option<&Schema>, ty: &Type) -> Value {
    describe_type_depth(schema, ty, 0)
}

fn describe_type_depth(schema: Option<&Schema>, ty: &Type, depth: usize) -> Value {
    if depth >= MAX_CODEC_DEPTH {
        return Value::String("...".into());
    }
    match ty {
        Type::Unit => serde_json::json!({"kind": "Unit"}),
        Type::Bool => serde_json::json!({"kind": "Bool"}),
        Type::Int => serde_json::json!({"kind": "Int"}),
        Type::Float => serde_json::json!({"kind": "Float"}),
        Type::String => serde_json::json!({"kind": "String"}),
        Type::BytesView => serde_json::json!({"kind": "BytesView"}),
        Type::OptionInt => serde_json::json!({"kind": "OptionInt"}),
        Type::ResultInt => serde_json::json!({"kind": "ResultInt"}),
        Type::List(list_id) => {
            let elem = schema
                .and_then(|s| s.list_element(list_id).ok())
                .and_then(|raw| raw_list_element_to_type(schema?, raw))
                .map(|t| describe_type_depth(schema, &t, depth + 1))
                .unwrap_or(Value::Null);
            serde_json::json!({"kind": "List", "element": elem})
        }
        Type::Function(id) => {
            let name = schema
                .and_then(|s| s.declaration(id).ok())
                .map(|d| d.name.as_str())
                .unwrap_or("Function");
            serde_json::json!({"kind": "Function", "name": name})
        }
        Type::Named(id) => {
            let Some(schema) = schema else {
                return serde_json::json!({"kind": "Named"});
            };
            let Ok(decl) = schema.declaration(id) else {
                return serde_json::json!({"kind": "Named"});
            };
            if is_map_decl_name(&decl.name) {
                if let Some((key_raw, val_raw)) = map_entry_types(schema, decl) {
                    let key_val = raw_type_to_type(schema, key_raw)
                        .map(|t| describe_type_depth(Some(schema), &t, depth + 1))
                        .unwrap_or(Value::Null);
                    let val_val = raw_type_to_type(schema, val_raw)
                        .map(|t| describe_type_depth(Some(schema), &t, depth + 1))
                        .unwrap_or(Value::Null);
                    return serde_json::json!({
                        "kind": "Map",
                        "key": key_val,
                        "value": val_val,
                    });
                }
            }
            match &decl.kind {
                RawDeclKind::Struct(fields) => {
                    let fields_json: Vec<Value> = fields
                        .iter()
                        .map(|f| {
                            let fty = raw_type_to_type(schema, f.ty)
                                .map(|t| describe_type_depth(Some(schema), &t, depth + 1))
                                .unwrap_or(Value::Null);
                            serde_json::json!({"name": f.name, "type": fty})
                        })
                        .collect();
                    serde_json::json!({
                        "kind": "Struct",
                        "name": decl.name,
                        "fields": fields_json,
                    })
                }
                RawDeclKind::Enum(variants) => {
                    let variants_json: Vec<Value> = variants
                        .iter()
                        .map(|v| {
                            let payloads: Vec<Value> = v
                                .payloads
                                .iter()
                                .map(|p| {
                                    raw_type_to_type(schema, *p)
                                        .map(|t| describe_type_depth(Some(schema), &t, depth + 1))
                                        .unwrap_or(Value::Null)
                                })
                                .collect();
                            serde_json::json!({"name": v.name, "payloads": payloads})
                        })
                        .collect();
                    serde_json::json!({
                        "kind": "Enum",
                        "name": decl.name,
                        "variants": variants_json,
                    })
                }
                RawDeclKind::Function { .. } => {
                    serde_json::json!({"kind": "Function", "name": decl.name})
                }
            }
        }
    }
}

fn is_map_decl_name(name: &str) -> bool {
    name.starts_with("_qi_generic_type_map_")
}

fn map_entry_types(
    schema: &Schema,
    decl: &lyi_hir::schema::RawDecl,
) -> Option<(RawType, RawType)> {
    let RawDeclKind::Struct(fields) = &decl.kind else {
        return None;
    };
    if fields.len() != 1 || fields[0].name != "entries" {
        return None;
    }
    let RawType::List(RawListElement::Named(entry_raw_id)) = fields[0].ty else {
        return None;
    };
    let entry_type_id = schema.type_id(entry_raw_id)?;
    let entry_decl = schema.declaration(&entry_type_id).ok()?;
    let RawDeclKind::Struct(entry_fields) = &entry_decl.kind else {
        return None;
    };
    if entry_fields.len() != 2 || entry_fields[0].name != "key" || entry_fields[1].name != "value" {
        return None;
    }
    Some((entry_fields[0].ty, entry_fields[1].ty))
}

fn raw_list_element_to_type(schema: &Schema, elem: RawListElement) -> Option<Type> {
    Some(match elem {
        RawListElement::String => Type::String,
        RawListElement::Bool => Type::Bool,
        RawListElement::Int => Type::Int,
        RawListElement::Float => Type::Float,
        RawListElement::OptionInt => Type::OptionInt,
        RawListElement::ResultInt => Type::ResultInt,
        RawListElement::Named(id) => Type::Named(schema.type_id(id)?),
        RawListElement::Function(id) => Type::Function(schema.type_id(id)?),
    })
}

fn raw_type_to_type(schema: &Schema, raw: RawType) -> Option<Type> {
    Some(match raw {
        RawType::String => Type::String,
        RawType::Bool => Type::Bool,
        RawType::Int => Type::Int,
        RawType::Float => Type::Float,
        RawType::OptionInt => Type::OptionInt,
        RawType::ResultInt => Type::ResultInt,
        RawType::Named(id) => Type::Named(schema.type_id(id)?),
        RawType::Function(id) => Type::Function(schema.type_id(id)?),
        RawType::List(elem) => Type::List(schema.list_type(elem)?),
    })
}

pub fn encode_value(
    context: &mut ValueContext,
    schema: Option<&Schema>,
    expected: &Type,
    json: &Value,
    limits: &OperationLimits,
    service_limits: &ServiceLimits,
    path: &str,
) -> Result<CheckedValue, JsonSchemaError> {
    encode_value_depth(context, schema, expected, json, limits, service_limits, path, 0)
}

#[allow(clippy::too_many_arguments)]
fn encode_value_depth(
    context: &mut ValueContext,
    schema: Option<&Schema>,
    expected: &Type,
    json: &Value,
    limits: &OperationLimits,
    service_limits: &ServiceLimits,
    path: &str,
    depth: usize,
) -> Result<CheckedValue, JsonSchemaError> {
    checkpoint(limits)?;
    if depth > MAX_CODEC_DEPTH.min(service_limits.max_json_depth) {
        return Err(JsonSchemaError::Codec(format!(
            "JSON nesting depth exceeded at {path}"
        )));
    }
    match expected {
        Type::Unit => Err(JsonSchemaError::Codec(format!(
            "Unit cannot be encoded as a parameter at {path}"
        ))),
        Type::Bool => json
            .as_bool()
            .ok_or_else(|| JsonSchemaError::Codec(format!("expected Bool at {path}")))
            .and_then(|v| Ok(context.boolean(v)?)),
        Type::Int => match json.as_i64() {
            Some(v) => Ok(context.integer(v)?),
            None => Err(JsonSchemaError::Codec(format!(
                "expected signed 64-bit Int at {path}"
            ))),
        },
        Type::Float => {
            let num = json
                .as_f64()
                .ok_or_else(|| JsonSchemaError::Codec(format!("expected finite Float at {path}")))?;
            let finite = FiniteFloat::new(num).map_err(|_| {
                JsonSchemaError::Codec(format!("non-finite Float at {path}"))
            })?;
            Ok(context.float(finite)?)
        }
        Type::String => {
            let text = json
                .as_str()
                .ok_or_else(|| JsonSchemaError::Codec(format!("expected String at {path}")))?;
            if text.len() > service_limits.max_bytes {
                return Err(JsonSchemaError::Codec(format!(
                    "string exceeds max_bytes at {path}"
                )));
            }
            Ok(context.string(text)?)
        }
        Type::BytesView => match json {
            Value::String(text) => {
                if text.len() > service_limits.max_bytes {
                    return Err(JsonSchemaError::Codec(format!(
                        "BytesView exceeds max_bytes at {path}"
                    )));
                }
                Ok(context.bytes_view(text.as_bytes())?)
            }
            Value::Array(arr) => {
                if arr.len() > service_limits.max_bytes {
                    return Err(JsonSchemaError::Codec(format!(
                        "BytesView exceeds max_bytes at {path}"
                    )));
                }
                let mut bytes = Vec::with_capacity(arr.len());
                for (i, item) in arr.iter().enumerate() {
                    let b = item.as_u64().and_then(|v| u8::try_from(v).ok()).ok_or_else(|| {
                        JsonSchemaError::Codec(format!(
                            "expected byte 0..=255 at {path}[{i}]"
                        ))
                    })?;
                    bytes.push(b);
                }
                Ok(context.bytes_view(&bytes)?)
            }
            _ => Err(JsonSchemaError::Codec(format!(
                "expected String or byte array for BytesView at {path}"
            ))),
        },
        Type::OptionInt => match json {
            Value::Null => Ok(context.option_int(None)?),
            Value::Number(_) => {
                let v = json.as_i64().ok_or_else(|| {
                    JsonSchemaError::Codec(format!("expected Int or null for OptionInt at {path}"))
                })?;
                Ok(context.option_int(Some(v))?)
            }
            _ => Err(JsonSchemaError::Codec(format!(
                "expected Int or null for OptionInt at {path}"
            ))),
        },
        Type::ResultInt => {
            let obj = json.as_object().ok_or_else(|| {
                JsonSchemaError::Codec(format!("expected {{\"Ok\": Int}} or {{\"Err\": String}} at {path}"))
            })?;
            if obj.len() != 1 {
                return Err(JsonSchemaError::Codec(format!(
                    "expected single-key ResultInt object at {path}"
                )));
            }
            if let Some(ok_val) = obj.get("Ok") {
                let v = ok_val.as_i64().ok_or_else(|| {
                    JsonSchemaError::Codec(format!("expected Int in ResultInt::Ok at {path}"))
                })?;
                Ok(context.result_ok_int(v)?)
            } else if let Some(err_val) = obj.get("Err") {
                let msg = err_val.as_str().ok_or_else(|| {
                    JsonSchemaError::Codec(format!("expected String in ResultInt::Err at {path}"))
                })?;
                Ok(context.result_err_int(msg, Span::empty(SourceId::new(0), 0))?)
            } else {
                Err(JsonSchemaError::Codec(format!(
                    "expected ResultInt key Ok or Err at {path}"
                )))
            }
        }
        Type::List(list_id) => {
            let schema = schema.ok_or(ValueError::MissingSchema)?;
            let elem_raw = schema
                .list_element(list_id)
                .map_err(|_| ValueError::ForeignSchema)?;
            let elem_ty = raw_list_element_to_type(schema, elem_raw)
                .ok_or(ValueError::ForeignSchema)?;
            encode_list(
                context,
                schema,
                list_id,
                &elem_ty,
                json,
                limits,
                service_limits,
                path,
                depth,
            )
        }
        Type::Function(_) => Err(JsonSchemaError::Codec(format!(
            "Function values cannot be passed via JSON at {path}"
        ))),
        Type::Named(type_id) => {
            let schema = schema.ok_or(ValueError::MissingSchema)?;
            let decl = schema
                .declaration(type_id)
                .map_err(|_| ValueError::ForeignSchema)?;
            if is_map_decl_name(&decl.name) {
                return encode_map(
                    context,
                    schema,
                    type_id,
                    decl,
                    json,
                    limits,
                    service_limits,
                    path,
                    depth,
                );
            }
            match &decl.kind {
                RawDeclKind::Struct(fields) => {
                    if let Some((_, arr_len)) = qi_frontend::decode_fixed_array_struct_name(&decl.name) {
                        let items = json.as_array().ok_or_else(|| {
                            JsonSchemaError::Codec(format!(
                                "expected JSON array of length {arr_len} at {path}"
                            ))
                        })?;
                        if items.len() != arr_len {
                            return Err(JsonSchemaError::Codec(format!(
                                "fixed-size array at {path} expects {arr_len} element(s), got {}",
                                items.len()
                            )));
                        }
                        let mut values = Vec::with_capacity(arr_len);
                        for (idx, (field, item)) in fields.iter().zip(items.iter()).enumerate() {
                            let field_ty = raw_type_to_type(schema, field.ty)
                                .ok_or(ValueError::ForeignSchema)?;
                            let item_path = format!("{path}[{idx}]");
                            values.push(encode_value_depth(
                                context,
                                Some(schema),
                                &field_ty,
                                item,
                                limits,
                                service_limits,
                                &item_path,
                                depth + 1,
                            )?);
                        }
                        return Ok(context.structure(type_id, &values)?);
                    }
                    let obj = json.as_object().ok_or_else(|| {
                        JsonSchemaError::Codec(format!(
                            "expected JSON object for struct `{}` at {path}",
                            decl.name
                        ))
                    })?;
                    for key in obj.keys() {
                        if !fields.iter().any(|f| f.name == *key) {
                            return Err(JsonSchemaError::Codec(format!(
                                "unknown field `{key}` for struct `{}` at {path}",
                                decl.name
                            )));
                        }
                    }
                    let mut values = Vec::with_capacity(fields.len());
                    for field in fields {
                        let field_json = obj.get(&field.name).ok_or_else(|| {
                            JsonSchemaError::Codec(format!(
                                "missing required field `{}` for struct `{}` at {path}",
                                field.name, decl.name
                            ))
                        })?;
                        let field_ty = raw_type_to_type(schema, field.ty)
                            .ok_or(ValueError::ForeignSchema)?;
                        let field_path = format!("{path}.{}", field.name);
                        values.push(encode_value_depth(
                            context,
                            Some(schema),
                            &field_ty,
                            field_json,
                            limits,
                            service_limits,
                            &field_path,
                            depth + 1,
                        )?);
                    }
                    Ok(context.structure(type_id, &values)?)
                }
                RawDeclKind::Enum(variants) => encode_enum(
                    context,
                    schema,
                    type_id,
                    &decl.name,
                    variants,
                    json,
                    limits,
                    service_limits,
                    path,
                    depth,
                ),
                RawDeclKind::Function { .. } => Err(JsonSchemaError::Codec(format!(
                    "Function values cannot be passed via JSON at {path}"
                ))),
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn encode_list(
    context: &mut ValueContext,
    schema: &Schema,
    list_id: &ListTypeId,
    elem_ty: &Type,
    json: &Value,
    limits: &OperationLimits,
    service_limits: &ServiceLimits,
    path: &str,
    depth: usize,
) -> Result<CheckedValue, JsonSchemaError> {
    let items = json
        .as_array()
        .ok_or_else(|| JsonSchemaError::Codec(format!("expected JSON array at {path}")))?;
    if items.len() > limits.lists.max_list_elements {
        return Err(JsonSchemaError::Value(ValueError::ListElementsExceeded));
    }
    let mut encoded = Vec::with_capacity(items.len());
    for (idx, item) in items.iter().enumerate() {
        if idx % limits.lists.checkpoint_batch_elements == 0 {
            checkpoint(limits)?;
        }
        let item_path = format!("{path}[{idx}]");
        encoded.push(encode_value_depth(
            context,
            Some(schema),
            elem_ty,
            item,
            limits,
            service_limits,
            &item_path,
            depth + 1,
        )?);
    }
    Ok(context.list_from_values(list_id, &encoded)?)
}

#[allow(clippy::too_many_arguments)]
fn encode_enum(
    context: &mut ValueContext,
    schema: &Schema,
    type_id: &SchemaTypeId,
    enum_name: &str,
    variants: &[lyi_hir::schema::RawVariant],
    json: &Value,
    limits: &OperationLimits,
    service_limits: &ServiceLimits,
    path: &str,
    depth: usize,
) -> Result<CheckedValue, JsonSchemaError> {
    let (variant_name, raw_payload) = match json {
        Value::String(name) => (name.as_str(), None),
        Value::Object(obj) if obj.len() == 1 => {
            let (k, v) = obj.iter().next().expect("checked len == 1");
            (k.as_str(), Some(v))
        }
        _ => {
            return Err(JsonSchemaError::Codec(format!(
                "expected enum `{enum_name}` as string or single-key object at {path}"
            )))
        }
    };
    let (variant_index, variant) = variants
        .iter()
        .enumerate()
        .find(|(_, v)| v.name == variant_name)
        .ok_or_else(|| {
            JsonSchemaError::Codec(format!(
                "unknown variant `{variant_name}` for enum `{enum_name}` at {path}"
            ))
        })?;
    let mut payloads = Vec::with_capacity(variant.payloads.len());
    match (variant.payloads.len(), raw_payload) {
        (0, None) | (0, Some(Value::Null)) => {}
        (0, Some(Value::Array(arr))) if arr.is_empty() => {}
        (0, Some(_)) => {
            return Err(JsonSchemaError::Codec(format!(
                "unit variant `{enum_name}::{variant_name}` expects no payload at {path}"
            )))
        }
        (1, Some(single)) => {
            let ty = raw_type_to_type(schema, variant.payloads[0]).ok_or(ValueError::ForeignSchema)?;
            let item = match single {
                // Also accept `[val]` if caller used uniform array payload encoding.
                Value::Array(arr) if arr.len() == 1 && !matches!(ty, Type::List(_)) => &arr[0],
                other => other,
            };
            payloads.push(encode_value_depth(
                context,
                Some(schema),
                &ty,
                item,
                limits,
                service_limits,
                &format!("{path}.{variant_name}"),
                depth + 1,
            )?);
        }
        (n, Some(Value::Array(arr))) if arr.len() == n => {
            for (i, (raw_ty, item)) in variant.payloads.iter().zip(arr).enumerate() {
                let ty = raw_type_to_type(schema, *raw_ty).ok_or(ValueError::ForeignSchema)?;
                payloads.push(encode_value_depth(
                    context,
                    Some(schema),
                    &ty,
                    item,
                    limits,
                    service_limits,
                    &format!("{path}.{variant_name}[{i}]"),
                    depth + 1,
                )?);
            }
        }
        (n, _) => {
            return Err(JsonSchemaError::Codec(format!(
                "variant `{enum_name}::{variant_name}` expects {n} payload(s) at {path}"
            )))
        }
    }
    Ok(context.enumeration(type_id, variant_index, &payloads)?)
}

#[allow(clippy::too_many_arguments)]
fn encode_map(
    context: &mut ValueContext,
    schema: &Schema,
    type_id: &SchemaTypeId,
    decl: &lyi_hir::schema::RawDecl,
    json: &Value,
    limits: &OperationLimits,
    service_limits: &ServiceLimits,
    path: &str,
    depth: usize,
) -> Result<CheckedValue, JsonSchemaError> {
    let RawDeclKind::Struct(fields) = &decl.kind else {
        return Err(JsonSchemaError::Value(ValueError::ExpectedTypeMismatch));
    };
    let RawType::List(RawListElement::Named(entry_raw_id)) = fields[0].ty else {
        return Err(JsonSchemaError::Value(ValueError::ExpectedTypeMismatch));
    };
    let list_id = schema
        .list_type(RawListElement::Named(entry_raw_id))
        .ok_or(ValueError::ForeignSchema)?;
    let entry_type_id = schema
        .type_id(entry_raw_id)
        .ok_or(ValueError::ForeignSchema)?;
    let (key_raw, val_raw) =
        map_entry_types(schema, decl).ok_or(ValueError::ExpectedTypeMismatch)?;
    let key_ty = raw_type_to_type(schema, key_raw).ok_or(ValueError::ForeignSchema)?;
    let val_ty = raw_type_to_type(schema, val_raw).ok_or(ValueError::ForeignSchema)?;

    let mut entry_values = Vec::new();
    match json {
        Value::Object(obj) if obj.len() == 1 && obj.get("entries").is_some_and(Value::is_array) => {
            let entries = obj["entries"].as_array().unwrap();
            for (idx, item) in entries.iter().enumerate() {
                let item_obj = item.as_object().ok_or_else(|| {
                    JsonSchemaError::Codec(format!("expected {{key, value}} at {path}.entries[{idx}]"))
                })?;
                let k_val = item_obj.get("key").ok_or_else(|| {
                    JsonSchemaError::Codec(format!("missing `key` at {path}.entries[{idx}]"))
                })?;
                let v_val = item_obj.get("value").ok_or_else(|| {
                    JsonSchemaError::Codec(format!("missing `value` at {path}.entries[{idx}]"))
                })?;
                let k = encode_value_depth(
                    context,
                    Some(schema),
                    &key_ty,
                    k_val,
                    limits,
                    service_limits,
                    &format!("{path}.entries[{idx}].key"),
                    depth + 1,
                )?;
                let v = encode_value_depth(
                    context,
                    Some(schema),
                    &val_ty,
                    v_val,
                    limits,
                    service_limits,
                    &format!("{path}.entries[{idx}].value"),
                    depth + 1,
                )?;
                entry_values.push(context.structure(&entry_type_id, &[k, v])?);
            }
        }
        Value::Object(obj) if key_raw == RawType::String => {
            if obj.len() > limits.lists.max_list_elements {
                return Err(JsonSchemaError::Value(ValueError::ListElementsExceeded));
            }
            for (idx, (k_str, v_val)) in obj.iter().enumerate() {
                if idx % limits.lists.checkpoint_batch_elements == 0 {
                    checkpoint(limits)?;
                }
                let k = context.string(k_str)?;
                let v = encode_value_depth(
                    context,
                    Some(schema),
                    &val_ty,
                    v_val,
                    limits,
                    service_limits,
                    &format!("{path}.{k_str}"),
                    depth + 1,
                )?;
                entry_values.push(context.structure(&entry_type_id, &[k, v])?);
            }
        }
        Value::Array(items) => {
            if items.len() > limits.lists.max_list_elements {
                return Err(JsonSchemaError::Value(ValueError::ListElementsExceeded));
            }
            for (idx, item) in items.iter().enumerate() {
                if idx % limits.lists.checkpoint_batch_elements == 0 {
                    checkpoint(limits)?;
                }
                let item_obj = item.as_object().ok_or_else(|| {
                    JsonSchemaError::Codec(format!("expected {{key, value}} at {path}[{idx}]"))
                })?;
                let k_val = item_obj.get("key").ok_or_else(|| {
                    JsonSchemaError::Codec(format!("missing `key` at {path}[{idx}]"))
                })?;
                let v_val = item_obj.get("value").ok_or_else(|| {
                    JsonSchemaError::Codec(format!("missing `value` at {path}[{idx}]"))
                })?;
                let k = encode_value_depth(
                    context,
                    Some(schema),
                    &key_ty,
                    k_val,
                    limits,
                    service_limits,
                    &format!("{path}[{idx}].key"),
                    depth + 1,
                )?;
                let v = encode_value_depth(
                    context,
                    Some(schema),
                    &val_ty,
                    v_val,
                    limits,
                    service_limits,
                    &format!("{path}[{idx}].value"),
                    depth + 1,
                )?;
                entry_values.push(context.structure(&entry_type_id, &[k, v])?);
            }
        }
        _ => {
            return Err(JsonSchemaError::Codec(format!(
                "expected JSON object or [{{key, value}}] array for Map at {path}"
            )))
        }
    }
    let list_val = context.list_from_values(&list_id, &entry_values)?;
    Ok(context.structure(type_id, &[list_val])?)
}

pub fn decode_value(
    context: &mut ValueContext,
    schema: Option<&Schema>,
    expected: &Type,
    value: &CheckedValue,
    limits: &OperationLimits,
    service_limits: &ServiceLimits,
) -> Result<Value, JsonSchemaError> {
    let mut nodes = 0usize;
    decode_value_depth(
        context,
        schema,
        expected,
        value,
        limits,
        service_limits,
        0,
        &mut nodes,
    )
}

#[allow(clippy::too_many_arguments)]
fn decode_value_depth(
    context: &mut ValueContext,
    schema: Option<&Schema>,
    expected: &Type,
    value: &CheckedValue,
    limits: &OperationLimits,
    service_limits: &ServiceLimits,
    depth: usize,
    nodes: &mut usize,
) -> Result<Value, JsonSchemaError> {
    checkpoint(limits)?;
    if depth > MAX_CODEC_DEPTH.min(service_limits.max_json_depth) {
        return Err(JsonSchemaError::Codec(
            "output JSON depth exceeds configured limit".into(),
        ));
    }
    *nodes += 1;
    if *nodes > service_limits.max_json_nodes {
        return Err(JsonSchemaError::Codec(
            "output JSON node count exceeds configured limit".into(),
        ));
    }
    match expected {
        Type::Unit => Ok(Value::Null),
        Type::Bool => Ok(Value::Bool(context.as_bool(value)?)),
        Type::Int => Ok(Value::Number(Number::from(context.as_int(value)?))),
        Type::Float => {
            let f = context.as_float(value)?.get();
            Number::from_f64(f)
                .map(Value::Number)
                .ok_or_else(|| JsonSchemaError::Codec("non-finite Float output".into()))
        }
        Type::String => Ok(Value::String(context.as_string(value)?.to_owned())),
        Type::BytesView => Err(JsonSchemaError::Codec(
            "BytesView cannot escape as an output".into(),
        )),
        Type::OptionInt => match context.as_option_int(value)? {
            Some(v) => Ok(Value::Number(Number::from(v))),
            None => Ok(Value::Null),
        },
        Type::ResultInt => match context.as_result_int(value)? {
            Ok(v) => Ok(serde_json::json!({"Ok": v})),
            Err((msg, _)) => Ok(serde_json::json!({"Err": msg})),
        },
        Type::List(list_id) => {
            let schema = schema.ok_or(ValueError::MissingSchema)?;
            context.validate_type(value, expected)?;
            let elem_raw = schema
                .list_element(list_id)
                .map_err(|_| ValueError::ForeignSchema)?;
            let elem_ty = raw_list_element_to_type(schema, elem_raw)
                .ok_or(ValueError::ForeignSchema)?;
            let len = context.list_length(value)?;
            let mut arr = Vec::with_capacity(len.max(0) as usize);
            for i in 0..len {
                if (i as usize) % limits.lists.checkpoint_batch_elements == 0 {
                    checkpoint(limits)?;
                }
                let child = context.list_get(value, i)?;
                arr.push(decode_value_depth(
                    context,
                    Some(schema),
                    &elem_ty,
                    &child,
                    limits,
                    service_limits,
                    depth + 1,
                    nodes,
                )?);
            }
            Ok(Value::Array(arr))
        }
        Type::Function(_) => Err(JsonSchemaError::Codec(
            "Function outputs cannot be serialized to JSON".into(),
        )),
        Type::Named(type_id) => {
            let schema = schema.ok_or(ValueError::MissingSchema)?;
            context.validate_type(value, expected)?;
            let decl = schema
                .declaration(type_id)
                .map_err(|_| ValueError::ForeignSchema)?;
            if is_map_decl_name(&decl.name) {
                return decode_map(
                    context,
                    schema,
                    decl,
                    value,
                    limits,
                    service_limits,
                    depth,
                    nodes,
                );
            }
            if qi_frontend::decode_fixed_array_struct_name(&decl.name).is_some() {
                if let RawDeclKind::Struct(fields) = &decl.kind {
                    let mut arr = Vec::with_capacity(fields.len());
                    for (idx, field) in fields.iter().enumerate() {
                        let child = context.field(value, idx)?;
                        let field_ty = raw_type_to_type(schema, field.ty)
                            .ok_or(ValueError::ForeignSchema)?;
                        arr.push(decode_value_depth(
                            context,
                            Some(schema),
                            &field_ty,
                            &child,
                            limits,
                            service_limits,
                            depth + 1,
                            nodes,
                        )?);
                    }
                    return Ok(Value::Array(arr));
                }
            }
            match &decl.kind {
                RawDeclKind::Struct(fields) => {
                    let mut map = Map::new();
                    for (idx, field) in fields.iter().enumerate() {
                        let child = context.field(value, idx)?;
                        let child_ty = raw_type_to_type(schema, field.ty)
                            .ok_or(ValueError::ForeignSchema)?;
                        map.insert(
                            field.name.clone(),
                            decode_value_depth(
                                context,
                                Some(schema),
                                &child_ty,
                                &child,
                                limits,
                                service_limits,
                                depth + 1,
                                nodes,
                            )?,
                        );
                    }
                    Ok(Value::Object(map))
                }
                RawDeclKind::Enum(variants) => {
                    let tag = context.variant(value)?;
                    let variant = variants
                        .get(tag)
                        .ok_or(ValueError::VariantOutOfBounds { index: tag })?;
                    match variant.payloads.len() {
                        0 => Ok(Value::String(variant.name.clone())),
                        1 => {
                            let child = context.payload(value, 0)?;
                            let child_ty = raw_type_to_type(schema, variant.payloads[0])
                                .ok_or(ValueError::ForeignSchema)?;
                            let decoded = decode_value_depth(
                                context,
                                Some(schema),
                                &child_ty,
                                &child,
                                limits,
                                service_limits,
                                depth + 1,
                                nodes,
                            )?;
                            let mut obj = Map::new();
                            obj.insert(variant.name.clone(), decoded);
                            Ok(Value::Object(obj))
                        }
                        n => {
                            let mut payloads = Vec::with_capacity(n);
                            for (i, raw_ty) in variant.payloads.iter().enumerate() {
                                let child = context.payload(value, i)?;
                                let child_ty = raw_type_to_type(schema, *raw_ty)
                                    .ok_or(ValueError::ForeignSchema)?;
                                payloads.push(decode_value_depth(
                                    context,
                                    Some(schema),
                                    &child_ty,
                                    &child,
                                    limits,
                                    service_limits,
                                    depth + 1,
                                    nodes,
                                )?);
                            }
                            let mut obj = Map::new();
                            obj.insert(variant.name.clone(), Value::Array(payloads));
                            Ok(Value::Object(obj))
                        }
                    }
                }
                RawDeclKind::Function { .. } => Err(JsonSchemaError::Codec(
                    "Function outputs cannot be serialized to JSON".into(),
                )),
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn decode_map(
    context: &mut ValueContext,
    schema: &Schema,
    decl: &lyi_hir::schema::RawDecl,
    value: &CheckedValue,
    limits: &OperationLimits,
    service_limits: &ServiceLimits,
    depth: usize,
    nodes: &mut usize,
) -> Result<Value, JsonSchemaError> {
    let (key_raw, val_raw) =
        map_entry_types(schema, decl).ok_or(ValueError::ExpectedTypeMismatch)?;
    let key_ty = raw_type_to_type(schema, key_raw).ok_or(ValueError::ForeignSchema)?;
    let val_ty = raw_type_to_type(schema, val_raw).ok_or(ValueError::ForeignSchema)?;
    let entries_val = context.field(value, 0)?;
    let len = context.list_length(&entries_val)?;
    if key_raw == RawType::String {
        let mut obj = Map::new();
        for i in 0..len {
            if (i as usize) % limits.lists.checkpoint_batch_elements == 0 {
                checkpoint(limits)?;
            }
            let entry = context.list_get(&entries_val, i)?;
            let k = context.field(&entry, 0)?;
            let k_str = context.as_string(&k)?.to_owned();
            let v = context.field(&entry, 1)?;
            let v_json = decode_value_depth(
                context,
                Some(schema),
                &val_ty,
                &v,
                limits,
                service_limits,
                depth + 1,
                nodes,
            )?;
            obj.insert(k_str, v_json);
        }
        Ok(Value::Object(obj))
    } else {
        let mut arr = Vec::with_capacity(len.max(0) as usize);
        for i in 0..len {
            if (i as usize) % limits.lists.checkpoint_batch_elements == 0 {
                checkpoint(limits)?;
            }
            let entry = context.list_get(&entries_val, i)?;
            let k = context.field(&entry, 0)?;
            let v = context.field(&entry, 1)?;
            let k_json = decode_value_depth(
                context,
                Some(schema),
                &key_ty,
                &k,
                limits,
                service_limits,
                depth + 1,
                nodes,
            )?;
            let v_json = decode_value_depth(
                context,
                Some(schema),
                &val_ty,
                &v,
                limits,
                service_limits,
                depth + 1,
                nodes,
            )?;
            arr.push(serde_json::json!({"key": k_json, "value": v_json}));
        }
        Ok(Value::Array(arr))
    }
}
