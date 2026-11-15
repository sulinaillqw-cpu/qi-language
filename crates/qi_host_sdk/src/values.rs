//! Schema contracts and value construction bound by declaration/member names.
use std::collections::BTreeMap;

use lyi_hir::{
    schema::{ListTypeId, RawDeclKind, RawListElement, RawType, Schema, SchemaTypeId},
    Type,
};
use lyi_vm::{CheckedValue, ValueContext, ValueError};

#[derive(Debug)]
struct Shape {
    ty: SchemaTypeId,
    raw_id: u32,
    fields: BTreeMap<String, usize>,
    variants: BTreeMap<String, usize>,
    is_function: bool,
}

#[derive(Debug)]
pub struct SchemaBindings {
    schema: Schema,
    shapes: BTreeMap<String, Shape>,
}
impl SchemaBindings {
    pub fn new(schema: &Schema) -> Result<Self, String> {
        let mut shapes = BTreeMap::new();
        for index in 0..schema.declaration_count() {
            let (ty, declaration) = schema.declaration_at(index).ok_or("missing declaration")?;
            let mut fields = BTreeMap::new();
            let mut variants = BTreeMap::new();
            match &declaration.kind {
                RawDeclKind::Struct(members) => {
                    for (index, field) in members.iter().enumerate() {
                        fields.insert(field.name.clone(), index);
                    }
                }
                RawDeclKind::Enum(members) => {
                    for (index, variant) in members.iter().enumerate() {
                        variants.insert(variant.name.clone(), index);
                    }
                }
                RawDeclKind::Function { .. } => {}
            }
            shapes.insert(
                declaration.name.clone(),
                Shape {
                    ty,
                    raw_id: declaration.id,
                    fields,
                    variants,
                    is_function: matches!(declaration.kind, RawDeclKind::Function { .. }),
                },
            );
        }
        Ok(Self {
            schema: schema.clone(),
            shapes,
        })
    }
    fn shape(&self, name: &str) -> Result<&Shape, String> {
        self.shapes
            .get(name)
            .ok_or_else(|| format!("missing schema type {name}"))
    }
    pub fn raw_type(&self, name: &str) -> Result<RawType, String> {
        let shape = self.shape(name)?;
        Ok(if shape.is_function {
            RawType::Function(shape.raw_id)
        } else {
            RawType::Named(shape.raw_id)
        })
    }
    pub fn named_type(&self, name: &str) -> Result<Type, String> {
        let shape = self.shape(name)?;
        Ok(if shape.is_function {
            Type::Function(shape.ty.clone())
        } else {
            Type::Named(shape.ty.clone())
        })
    }
    /// Resolves an existing structural function signature in this program's schema.
    pub fn function_type(&self, parameters: &[Type], result: &Type) -> Result<Type, String> {
        for shape in self.shapes.values().filter(|shape| shape.is_function) {
            let (raw_parameters, raw_result) = self
                .schema
                .function_signature(&shape.ty)
                .map_err(|error| error.to_string())?;
            let actual_parameters = raw_parameters
                .iter()
                .map(|raw| self.schema.bind_type(*raw))
                .collect::<Result<Vec<_>, _>>()
                .map_err(|error| error.to_string())?;
            let actual_result = raw_result
                .map(|raw| self.schema.bind_type(raw))
                .transpose()
                .map_err(|error| error.to_string())?
                .unwrap_or(Type::Unit);
            if actual_parameters == parameters && actual_result == *result {
                return Ok(Type::Function(shape.ty.clone()));
            }
        }
        Err("missing function signature in this schema".into())
    }
    pub fn module_type(&self, namespace: Option<&str>, name: &str) -> Result<Type, String> {
        self.named_type(&qi_frontend::schema_type_name(namespace, name))
    }
    pub fn named_list(&self, name: &str) -> Result<ListTypeId, String> {
        let shape = self.shape(name)?;
        let element = if shape.is_function {
            RawListElement::Function(shape.raw_id)
        } else {
            RawListElement::Named(shape.raw_id)
        };
        self.schema
            .list_type(element)
            .ok_or_else(|| format!("missing List<{name}>"))
    }
    pub fn check_struct(&self, name: &str, expected: &[(&str, RawType)]) -> Result<(), String> {
        let shape = self.shape(name)?;
        let declaration = self
            .schema
            .declaration(&shape.ty)
            .map_err(|error| error.to_string())?;
        let RawDeclKind::Struct(fields) = &declaration.kind else {
            return Err(format!("{name} must be a struct"));
        };
        if fields.len() != expected.len() {
            return Err(format!("{name} field count mismatch"));
        }
        for (name, ty) in expected {
            let index = shape
                .fields
                .get(*name)
                .ok_or_else(|| format!("missing {}.{name}", declaration.name))?;
            if fields[*index].ty != *ty {
                return Err(format!("wrong type for {}.{name}", declaration.name));
            }
        }
        Ok(())
    }
    pub fn check_enum(&self, name: &str, expected: &[(&str, Vec<RawType>)]) -> Result<(), String> {
        let shape = self.shape(name)?;
        let declaration = self
            .schema
            .declaration(&shape.ty)
            .map_err(|error| error.to_string())?;
        let RawDeclKind::Enum(variants) = &declaration.kind else {
            return Err(format!("{name} must be an enum"));
        };
        if variants.len() != expected.len() {
            return Err(format!("{name} variant count mismatch"));
        }
        for (name, payloads) in expected {
            let index = shape
                .variants
                .get(*name)
                .ok_or_else(|| format!("missing {}::{name}", declaration.name))?;
            if variants[*index].payloads != *payloads {
                return Err(format!("wrong payloads for {}::{name}", declaration.name));
            }
        }
        Ok(())
    }
    pub fn structure(
        &self,
        context: &mut ValueContext,
        name: &str,
        fields: Vec<(&str, CheckedValue)>,
    ) -> Result<CheckedValue, ValueError> {
        let shape = self
            .shapes
            .get(name)
            .ok_or(ValueError::ExpectedTypeMismatch)?;
        if fields.len() != shape.fields.len() {
            return Err(ValueError::FieldCount {
                expected: shape.fields.len(),
                actual: fields.len(),
            });
        }
        let mut slots = vec![None; fields.len()];
        for (name, value) in fields {
            let index = *shape
                .fields
                .get(name)
                .ok_or(ValueError::ExpectedTypeMismatch)?;
            if slots[index].is_some() {
                return Err(ValueError::ExpectedTypeMismatch);
            }
            slots[index] = Some(value);
        }
        let values: Result<Vec<_>, _> = slots
            .into_iter()
            .map(|value| value.ok_or(ValueError::ExpectedTypeMismatch))
            .collect();
        context.structure(&shape.ty, &values?)
    }
    pub fn enumeration(
        &self,
        context: &mut ValueContext,
        name: &str,
        variant: &str,
        payloads: &[CheckedValue],
    ) -> Result<CheckedValue, ValueError> {
        let shape = self
            .shapes
            .get(name)
            .ok_or(ValueError::ExpectedTypeMismatch)?;
        let index = *shape
            .variants
            .get(variant)
            .ok_or(ValueError::ExpectedTypeMismatch)?;
        context.enumeration(&shape.ty, index, payloads)
    }
    pub fn field(
        &self,
        context: &mut ValueContext,
        value: &CheckedValue,
        name: &str,
        field: &str,
    ) -> Result<CheckedValue, ValueError> {
        let shape = self
            .shapes
            .get(name)
            .ok_or(ValueError::ExpectedTypeMismatch)?;
        context.validate_type(value, &Type::Named(shape.ty.clone()))?;
        let index = *shape
            .fields
            .get(field)
            .ok_or(ValueError::ExpectedTypeMismatch)?;
        context.field(value, index)
    }
    pub fn is_variant(
        &self,
        context: &mut ValueContext,
        value: &CheckedValue,
        name: &str,
        variant: &str,
    ) -> Result<bool, ValueError> {
        let shape = self
            .shapes
            .get(name)
            .ok_or(ValueError::ExpectedTypeMismatch)?;
        context.validate_type(value, &Type::Named(shape.ty.clone()))?;
        let index = *shape
            .variants
            .get(variant)
            .ok_or(ValueError::ExpectedTypeMismatch)?;
        Ok(context.variant(value)? == index)
    }
}
