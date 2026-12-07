use crate::{
    dto::{BusinessError, Command, Filter, Record, RuleConfig, Snapshot},
    limits::{Measured, OperationLimits},
    values::Bindings,
    BUSINESS_SOURCE, SOURCE_NAME,
};
use lyi_diagnostics::SourceMap;
use lyi_hir::Type;
use lyi_vm::{CheckedValue, ValueContext, ValueError};
use qi_host_sdk::{BoundFunction, Program};
pub use qi_host_sdk::{HostError, HostErrorKind, SourceLocation};
/// Immutable candidate state belonging to one compiled schema.
/// Keeping an old handle lets the storage layer retain the committed snapshot.
#[derive(Debug, Clone)]
pub struct EngineState {
    value: CheckedValue,
    snapshot: Snapshot,
}

impl EngineState {
    pub fn snapshot(&self) -> &Snapshot {
        &self.snapshot
    }
}

#[derive(Debug)]
pub enum ApplyOutcome {
    Accepted(EngineState),
    Rejected(BusinessError),
}

#[derive(Debug)]
struct Functions {
    init: BoundFunction,
    validate: BoundFunction,
    apply: BoundFunction,
    apply_with_rule: BoundFunction,
    make_rule: BoundFunction,
    filter: BoundFunction,
}

/// Compiled inspection business contract backed by the reusable host SDK.
#[derive(Debug)]
pub struct Engine {
    program: Program,
    bindings: Bindings,
    functions: Functions,
    rule: CheckedValue,
    rule_config: RuleConfig,
}
impl Engine {
    pub fn new() -> Result<Self, HostError> {
        Self::from_source(SOURCE_NAME, BUSINESS_SOURCE)
    }
    pub fn from_source(name: &str, source: &str) -> Result<Self, HostError> {
        let program = Program::compile(name, source)?;
        let schema = program
            .schema()
            .ok_or_else(|| program.binding_error("missing schema"))?;
        let bindings = Bindings::bind(schema).map_err(|message| program.binding_error(message))?;
        let rule_type = bindings
            .rule_type()
            .map_err(|message| program.binding_error(message))?;
        let functions = Functions {
            init: program.bind_function("inspection_init", &[], &bindings.ty("State"))?,
            validate: program.bind_function(
                "inspection_validate_snapshot",
                &[bindings.ty("State")],
                &bindings.ty("ValidationResult"),
            )?,
            apply: program.bind_function(
                "inspection_apply",
                &[bindings.ty("State"), bindings.ty("Command")],
                &bindings.ty("ApplyResult"),
            )?,
            apply_with_rule: program.bind_function(
                "inspection_apply_with_rule",
                &[
                    bindings.ty("State"),
                    bindings.ty("Command"),
                    rule_type.clone(),
                ],
                &bindings.ty("ApplyResult"),
            )?,
            make_rule: program.bind_function("inspection_make_rule", &[Type::Bool], &rule_type)?,
            filter: program.bind_function(
                "inspection_filter",
                &[bindings.ty("State"), bindings.ty("Filter")],
                &Type::List(bindings.records.clone()),
            )?,
        };
        let rule = program
            .invoke(
                &functions.make_rule,
                &OperationLimits::default(),
                |context| Ok(vec![context.boolean(false)?]),
                |context, value| context.copy(value),
            )?
            .value;
        Ok(Self {
            program,
            bindings,
            functions,
            rule,
            rule_config: RuleConfig::default(),
        })
    }
    pub fn source_map(&self) -> &SourceMap {
        self.program.source_map()
    }
    pub fn rules(&self) -> RuleConfig {
        self.rule_config
    }

    /// Replaces the captured callback only after bounded construction succeeds.
    pub fn configure_rules(
        &mut self,
        rules: RuleConfig,
        limits: &OperationLimits,
    ) -> Result<Measured<RuleConfig>, HostError> {
        let result = self.program.invoke(
            &self.functions.make_rule,
            limits,
            |context| Ok(vec![context.boolean(rules.require_resolution_notes)?]),
            |context, value| context.copy(value),
        )?;
        self.rule = result.value;
        self.rule_config = rules;
        Ok(Measured {
            value: rules,
            usage: result.usage,
        })
    }
    pub fn init(&self, limits: &OperationLimits) -> Result<Measured<EngineState>, HostError> {
        self.program.invoke(
            &self.functions.init,
            limits,
            |_| Ok(vec![]),
            |context, value| {
                let snapshot = self.bindings.decode_snapshot(context, value)?;
                Ok(EngineState {
                    value: value.clone(),
                    snapshot,
                })
            },
        )
    }

    pub fn validate_snapshot(
        &self,
        snapshot: &Snapshot,
        limits: &OperationLimits,
    ) -> Result<Measured<Result<(), BusinessError>>, HostError> {
        self.program.invoke(
            &self.functions.validate,
            limits,
            |context| {
                Ok(vec![self
                    .bindings
                    .encode_snapshot(context, snapshot, limits)?])
            },
            |context, value| self.bindings.decode_validation(context, value),
        )
    }

    /// Recreates a validated, sorted state under this engine's schema.
    pub fn restore(
        &self,
        snapshot: &Snapshot,
        limits: &OperationLimits,
    ) -> Result<Measured<ApplyOutcome>, HostError> {
        self.import(snapshot, false, limits)
    }

    /// Checks a new import against the current callback before exposing a preview.
    pub fn preview_import(
        &self,
        snapshot: &Snapshot,
        limits: &OperationLimits,
    ) -> Result<Measured<ApplyOutcome>, HostError> {
        self.import(snapshot, true, limits)
    }

    fn import(
        &self,
        snapshot: &Snapshot,
        with_rule: bool,
        limits: &OperationLimits,
    ) -> Result<Measured<ApplyOutcome>, HostError> {
        self.program.invoke(
            if with_rule {
                &self.functions.apply_with_rule
            } else {
                &self.functions.apply
            },
            limits,
            |context| {
                // This is a structural encoding. Qi validates both states and sorts.
                let empty = self.bindings.encode_snapshot(
                    context,
                    &Snapshot {
                        next_id: 1,
                        records: vec![],
                    },
                    limits,
                )?;
                let command = self.bindings.encode_import(context, snapshot, limits)?;
                let mut arguments = vec![empty, command];
                if with_rule {
                    arguments.push(context.copy(&self.rule)?);
                }
                Ok(arguments)
            },
            |context, value| self.decode_apply(context, value),
        )
    }

    /// Produces a candidate and leaves every existing state handle usable.
    pub fn apply(
        &self,
        state: &EngineState,
        command: &Command,
        limits: &OperationLimits,
    ) -> Result<Measured<ApplyOutcome>, HostError> {
        self.program.invoke(
            &self.functions.apply_with_rule,
            limits,
            |context| {
                context.validate_type(&state.value, &self.bindings.ty("State"))?;
                let command = self.bindings.encode_command(context, command, limits)?;
                Ok(vec![
                    context.copy(&state.value)?,
                    command,
                    context.copy(&self.rule)?,
                ])
            },
            |context, value| self.decode_apply(context, value),
        )
    }

    pub fn filter(
        &self,
        state: &EngineState,
        query: &Filter,
        limits: &OperationLimits,
    ) -> Result<Measured<Vec<Record>>, HostError> {
        self.program.invoke(
            &self.functions.filter,
            limits,
            |context| {
                context.validate_type(&state.value, &self.bindings.ty("State"))?;
                let query = self.bindings.encode_filter(context, query)?;
                Ok(vec![context.copy(&state.value)?, query])
            },
            |context, value| self.bindings.decode_records(context, value),
        )
    }

    fn decode_apply(
        &self,
        context: &mut ValueContext,
        value: &CheckedValue,
    ) -> Result<ApplyOutcome, ValueError> {
        Ok(match self.bindings.decode_apply(context, value)? {
            Ok((value, snapshot)) => ApplyOutcome::Accepted(EngineState { value, snapshot }),
            Err(error) => ApplyOutcome::Rejected(error),
        })
    }
}
