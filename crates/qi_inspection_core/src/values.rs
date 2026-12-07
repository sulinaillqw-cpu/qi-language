//! Business-specific contracts and DTO conversion through the reusable SDK.
use crate::{
    dto::*,
    limits::{checkpoint, OperationLimits},
};
use lyi_hir::{
    schema::{ListTypeId, RawListElement, RawType, Schema},
    Type,
};
use lyi_vm::{CheckedValue, ValueContext, ValueError};
use qi_host_sdk::values::SchemaBindings;

#[derive(Debug)]
pub(crate) struct Bindings {
    schema: SchemaBindings,
    pub(crate) records: ListTypeId,
}
impl Bindings {
    pub(crate) fn bind(schema: &Schema) -> Result<Self, String> {
        let schema = SchemaBindings::new(schema)?;
        for name in [
            "Status",
            "Record",
            "State",
            "Draft",
            "Command",
            "ErrorTarget",
            "BusinessError",
            "ApplyResult",
            "ValidationResult",
            "CategoryFilter",
            "StatusFilter",
            "Filter",
        ] {
            schema.named_type(name)?;
        }
        let records = schema.named_list("Record")?;
        let bindings = Self { schema, records };
        let named = |name| {
            bindings
                .schema
                .raw_type(name)
                .expect("validated business type")
        };
        let string = RawType::String;
        let int = RawType::Int;
        let RawType::Named(record_id) = named("Record") else {
            return Err("Record must be nominal".into());
        };
        let list = RawType::List(RawListElement::Named(record_id));
        bindings
            .schema
            .check_enum("Status", &[("Open", vec![]), ("Resolved", vec![])])?;
        bindings.schema.check_struct(
            "Record",
            &[
                ("id", int),
                ("title", string),
                ("category", string),
                ("status", named("Status")),
                ("notes", string),
            ],
        )?;
        bindings
            .schema
            .check_struct("State", &[("next_id", int), ("records", list)])?;
        bindings.schema.check_struct(
            "Draft",
            &[
                ("title", string),
                ("category", string),
                ("status", named("Status")),
                ("notes", string),
            ],
        )?;
        bindings.schema.check_enum(
            "Command",
            &[
                ("Add", vec![named("Draft")]),
                ("Edit", vec![int, named("Draft")]),
                ("ImportReplace", vec![named("State")]),
                ("Delete", vec![int]),
            ],
        )?;
        bindings.schema.check_enum(
            "ErrorTarget",
            &[
                ("Document", vec![]),
                ("Field", vec![string]),
                ("RecordField", vec![int, string]),
            ],
        )?;
        bindings.schema.check_struct(
            "BusinessError",
            &[
                ("code", string),
                ("target", named("ErrorTarget")),
                ("message", string),
            ],
        )?;
        bindings.schema.check_enum(
            "ApplyResult",
            &[
                ("Accepted", vec![named("State")]),
                ("Rejected", vec![named("BusinessError")]),
            ],
        )?;
        bindings.schema.check_enum(
            "ValidationResult",
            &[("Valid", vec![]), ("Invalid", vec![named("BusinessError")])],
        )?;
        bindings.schema.check_enum(
            "CategoryFilter",
            &[("Any", vec![]), ("Exact", vec![string])],
        )?;
        bindings.schema.check_enum(
            "StatusFilter",
            &[("Any", vec![]), ("Exact", vec![named("Status")])],
        )?;
        bindings.schema.check_struct(
            "Filter",
            &[
                ("title_contains", string),
                ("category", named("CategoryFilter")),
                ("status", named("StatusFilter")),
            ],
        )?;
        Ok(bindings)
    }
    pub(crate) fn ty(&self, name: &str) -> Type {
        self.schema
            .named_type(name)
            .expect("validated business type")
    }
    pub(crate) fn rule_type(&self) -> Result<Type, String> {
        self.schema
            .function_type(&[self.ty("Draft")], &self.ty("ValidationResult"))
    }
    fn encode_status(
        &self,
        context: &mut ValueContext,
        status: Status,
    ) -> Result<CheckedValue, ValueError> {
        let name = match status {
            Status::Open => "Open",
            Status::Resolved => "Resolved",
        };
        self.schema.enumeration(context, "Status", name, &[])
    }

    fn encode_record(
        &self,
        context: &mut ValueContext,
        record: &Record,
    ) -> Result<CheckedValue, ValueError> {
        let id = context.integer(record.id)?;
        let title = context.string(&record.title)?;
        let category = context.string(&record.category)?;
        let status = self.encode_status(context, record.status)?;
        let notes = context.string(&record.notes)?;
        self.schema.structure(
            context,
            "Record",
            vec![
                ("id", id),
                ("title", title),
                ("category", category),
                ("status", status),
                ("notes", notes),
            ],
        )
    }

    pub(crate) fn encode_snapshot(
        &self,
        context: &mut ValueContext,
        snapshot: &Snapshot,
        limits: &OperationLimits,
    ) -> Result<CheckedValue, ValueError> {
        checkpoint(limits)?;
        if snapshot.records.len() > limits.lists.max_list_elements {
            return Err(ValueError::ListElementsExceeded);
        }
        let next_id = context.integer(snapshot.next_id)?;
        let mut records = Vec::with_capacity(snapshot.records.len());
        for record in &snapshot.records {
            checkpoint(limits)?;
            records.push(self.encode_record(context, record)?);
        }
        let records = context.list_from_values(&self.records, &records)?;
        self.schema.structure(
            context,
            "State",
            vec![("next_id", next_id), ("records", records)],
        )
    }

    fn encode_draft(
        &self,
        context: &mut ValueContext,
        draft: &Draft,
    ) -> Result<CheckedValue, ValueError> {
        let title = context.string(&draft.title)?;
        let category = context.string(&draft.category)?;
        let status = self.encode_status(context, draft.status)?;
        let notes = context.string(&draft.notes)?;
        self.schema.structure(
            context,
            "Draft",
            vec![
                ("title", title),
                ("category", category),
                ("status", status),
                ("notes", notes),
            ],
        )
    }

    pub(crate) fn encode_command(
        &self,
        context: &mut ValueContext,
        command: &Command,
        limits: &OperationLimits,
    ) -> Result<CheckedValue, ValueError> {
        match command {
            Command::Add(draft) => {
                let draft = self.encode_draft(context, draft)?;
                self.schema.enumeration(context, "Command", "Add", &[draft])
            }
            Command::Edit(id, draft) => {
                let id = context.integer(*id)?;
                let draft = self.encode_draft(context, draft)?;
                self.schema
                    .enumeration(context, "Command", "Edit", &[id, draft])
            }
            Command::ImportReplace(snapshot) => self.encode_import(context, snapshot, limits),
            Command::Delete(id) => {
                let id = context.integer(*id)?;
                self.schema.enumeration(context, "Command", "Delete", &[id])
            }
        }
    }

    pub(crate) fn encode_import(
        &self,
        context: &mut ValueContext,
        snapshot: &Snapshot,
        limits: &OperationLimits,
    ) -> Result<CheckedValue, ValueError> {
        let state = self.encode_snapshot(context, snapshot, limits)?;
        self.schema
            .enumeration(context, "Command", "ImportReplace", &[state])
    }

    pub(crate) fn encode_filter(
        &self,
        context: &mut ValueContext,
        filter: &Filter,
    ) -> Result<CheckedValue, ValueError> {
        let title = context.string(&filter.title_contains)?;
        let category = match &filter.category {
            CategoryFilter::Any => {
                self.schema
                    .enumeration(context, "CategoryFilter", "Any", &[])?
            }
            CategoryFilter::Exact(text) => {
                let text = context.string(text)?;
                self.schema
                    .enumeration(context, "CategoryFilter", "Exact", &[text])?
            }
        };
        let status = match filter.status {
            StatusFilter::Any => self
                .schema
                .enumeration(context, "StatusFilter", "Any", &[])?,
            StatusFilter::Exact(status) => {
                let status = self.encode_status(context, status)?;
                self.schema
                    .enumeration(context, "StatusFilter", "Exact", &[status])?
            }
        };
        self.schema.structure(
            context,
            "Filter",
            vec![
                ("title_contains", title),
                ("category", category),
                ("status", status),
            ],
        )
    }

    fn string_field(
        &self,
        context: &mut ValueContext,
        value: &CheckedValue,
        name: &str,
        field: &str,
    ) -> Result<String, ValueError> {
        let field = self.schema.field(context, value, name, field)?;
        Ok(context.as_string(&field)?.to_owned())
    }

    fn decode_record(
        &self,
        context: &mut ValueContext,
        value: &CheckedValue,
    ) -> Result<Record, ValueError> {
        context.validate_type(value, &self.ty("Record"))?;
        let id = self.schema.field(context, value, "Record", "id")?;
        let id = context.as_int(&id)?;
        let status = self.schema.field(context, value, "Record", "status")?;
        let status = if self.schema.is_variant(context, &status, "Status", "Open")? {
            Status::Open
        } else {
            Status::Resolved
        };
        Ok(Record {
            id,
            title: self.string_field(context, value, "Record", "title")?,
            category: self.string_field(context, value, "Record", "category")?,
            status,
            notes: self.string_field(context, value, "Record", "notes")?,
        })
    }

    pub(crate) fn decode_records(
        &self,
        context: &mut ValueContext,
        value: &CheckedValue,
    ) -> Result<Vec<Record>, ValueError> {
        context.validate_type(value, &Type::List(self.records.clone()))?;
        let count = context.list_length(value)?;
        let mut records = Vec::with_capacity(count as usize);
        for index in 0..count {
            let record = context.list_get(value, index)?;
            records.push(self.decode_record(context, &record)?);
        }
        Ok(records)
    }

    pub(crate) fn decode_snapshot(
        &self,
        context: &mut ValueContext,
        value: &CheckedValue,
    ) -> Result<Snapshot, ValueError> {
        context.validate_type(value, &self.ty("State"))?;
        let next_id = self.schema.field(context, value, "State", "next_id")?;
        let next_id = context.as_int(&next_id)?;
        let records = self.schema.field(context, value, "State", "records")?;
        Ok(Snapshot {
            next_id,
            records: self.decode_records(context, &records)?,
        })
    }

    fn decode_error(
        &self,
        context: &mut ValueContext,
        value: &CheckedValue,
    ) -> Result<BusinessError, ValueError> {
        context.validate_type(value, &self.ty("BusinessError"))?;
        let target = self
            .schema
            .field(context, value, "BusinessError", "target")?;
        let target = if self
            .schema
            .is_variant(context, &target, "ErrorTarget", "Document")?
        {
            ErrorTarget::Document
        } else if self
            .schema
            .is_variant(context, &target, "ErrorTarget", "Field")?
        {
            let name = context.payload(&target, 0)?;
            ErrorTarget::Field(context.as_string(&name)?.to_owned())
        } else {
            let id = context.payload(&target, 0)?;
            let name = context.payload(&target, 1)?;
            ErrorTarget::RecordField(context.as_int(&id)?, context.as_string(&name)?.to_owned())
        };
        Ok(BusinessError {
            code: self.string_field(context, value, "BusinessError", "code")?,
            target,
            message: self.string_field(context, value, "BusinessError", "message")?,
        })
    }

    pub(crate) fn decode_validation(
        &self,
        context: &mut ValueContext,
        value: &CheckedValue,
    ) -> Result<Result<(), BusinessError>, ValueError> {
        context.validate_type(value, &self.ty("ValidationResult"))?;
        if self
            .schema
            .is_variant(context, value, "ValidationResult", "Valid")?
        {
            return Ok(Ok(()));
        }
        let error = context.payload(value, 0)?;
        Ok(Err(self.decode_error(context, &error)?))
    }

    pub(crate) fn decode_apply(
        &self,
        context: &mut ValueContext,
        value: &CheckedValue,
    ) -> Result<Result<(CheckedValue, Snapshot), BusinessError>, ValueError> {
        context.validate_type(value, &self.ty("ApplyResult"))?;
        let payload = context.payload(value, 0)?;
        if self
            .schema
            .is_variant(context, value, "ApplyResult", "Accepted")?
        {
            let snapshot = self.decode_snapshot(context, &payload)?;
            return Ok(Ok((payload, snapshot)));
        }
        Ok(Err(self.decode_error(context, &payload)?))
    }
}
