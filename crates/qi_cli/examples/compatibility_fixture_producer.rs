//! Explicit one-time producer for new, reviewed compatibility fixtures.
//! CI only consumes the frozen files; it never runs this producer.
use lyi_build::*;
use lyi_bytecode::{
    lower_typed_program, lower_typed_program_for_preparation, prepare_program,
    schema::{ListSchemaLimits, SchemaLimits},
    PreparationLimits, TypedLoweringOptions,
};
use lyi_diagnostics::{SourceId, SourceMap};
use qi_frontend::QiSourceFile;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{fs, path::PathBuf};

struct Continue;
impl CodecControl for Continue {
    fn observe(&self, _: u64) -> Result<(), CodecAbort> {
        Ok(())
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .ok_or("new output directory required")?,
    );
    fs::create_dir(&path)?;
    let codec = CodecLimits {
        max_file_bytes: 16 * 1_048_576,
        max_sources: 100,
        max_source_path_bytes: 4096,
        max_declared_source_bytes: 16 * 1_048_576,
        max_one_text_bytes: 1_048_576,
        max_text_bytes: 16 * 1_048_576,
        max_named_types: 100,
        max_list_types: 100,
        max_members: 1000,
        max_functions: 1000,
        max_parameters: 10000,
        max_locals: 10000,
        max_instructions: 100000,
        max_workspace_bytes: 256 * 1_048_576,
        max_work: 100_000_000,
        max_legacy_cells: 100000,
        checkpoint_bytes: 4096,
    };
    let schema = SchemaLimits {
        max_declarations: 100,
        max_fields_per_struct: 100,
        max_variants_per_enum: 100,
        max_payloads_per_variant: 100,
        max_total_members: 1000,
        max_name_bytes: 4096,
        max_total_name_bytes: 65536,
        max_depth: 64,
        max_validation_work: 10_000_000,
    };
    let lists = ListSchemaLimits {
        max_raw_list_descriptors: 100,
        max_list_descriptors: 100,
        max_combined_type_nodes: 200,
        max_combined_type_edges: 1000,
        max_combined_type_depth: 64,
        max_list_resolution_work: 10_000_000,
    };
    let preparation = PreparationLimits {
        max_functions: 1000,
        max_instructions: 100000,
        max_type_slots: 100000,
        max_stack_depth: 4096,
        max_pending_nodes: 100000,
        max_input_text_bytes: 16 * 1_048_576,
        max_saved_state_slots: 1_000_000,
        max_workspace_bytes: 256 * 1_048_576,
        max_work: 100_000_000,
    };
    let options = CodecOptions {
        limits: &codec,
        schema: &schema,
        lists: &lists,
        preparation: &preparation,
        control: &Continue,
    };
    let mut manifest = Vec::new();
    for (version, source, expected) in [
        (10, "fun main() { println(\"compat-v10\") }\n", "compat-v10\n"),
        (11, "fun main() { let values = list_append(List<Int>(), 7)\n println(int_to_string(list_get(values, 0))) }\n", "7\n"),
        (12, "fun main() { println(1.25 + 2.5) }\n", "3.75\n"),
        (13, "fun maker(base: Int) -> fun(Int)->Int { return fun(value: Int) -> Int { return base + value } }\nfun main() { let callback = maker(40)\n println(int_to_string(callback(2))) }\n", "42\n"),
    ] {
        let mut map = SourceMap::new();
        let id = map.add_source("src/main.qi", source);
        let typed = qi_frontend::analyze(&[QiSourceFile { name:"src/main.qi".into(), text:source.into() }], &[id])
            .map_err(|e| format!("analyze v{version}: {e:?}"))?;
        let output = path.join(format!("v{version}.lybc"));
        if version == 10 {
            write_artifact(&lower_typed_program(&typed)?, &output)?;
        } else {
            let bytecode = lower_typed_program_for_preparation(&typed, &TypedLoweringOptions {
                max_functions:1000, max_instructions:100000, max_type_slots:100000,
                max_text_bytes:1_048_576, max_pending_nodes:100000,
                max_workspace_bytes:64*1_048_576, max_work:10_000_000 })?;
            let program = prepare_program(bytecode, &preparation)?;
            let declaration_count = program.program().schema().map(|s|s.declaration_count()).unwrap_or(0);
            // These specimens use only anonymous function types, with no nominal members.
            let unknown = lyi_diagnostics::Span::empty(SourceId::new(u32::MAX),0);
            let metadata = ArtifactMetadata {
                sources:vec![ArtifactSource { id, path:"src/main.qi".into(), utf8_bytes:source.len() as u32 }],
                types:(0..declaration_count).map(|_|ArtifactTypeSpans { declaration:unknown, members:vec![] }).collect(),
            };
            let bytes = match version {
                11 => encode_artifact(&program, &metadata, &options)?,
                12 => encode_v12_artifact(&program, &metadata, &options)?,
                13 => encode_latest_artifact(&program, &metadata, &options)?,
                _ => unreachable!(),
            };
            fs::write(&output, bytes)?;
        }
        let bytes = fs::read(output)?;
        assert_eq!(u16::from_le_bytes([bytes[6],bytes[7]]),version);
        fs::write(path.join(format!("v{version}.qi")),source)?;
        manifest.push(json!({"version":version,"path":format!("v{version}.lybc"),
            "bytes":bytes.len(),"sha256":format!("{:x}",Sha256::digest(&bytes)),
            "source":format!("v{version}.qi"),"source_sha256":format!("{:x}",Sha256::digest(source.as_bytes())),
            "expected_stdout":expected,
            "origin":"Explicit current shared version-specific writer on requirement 391; not an old compiler release or old-reader test"}));
    }
    fs::write(
        path.join("manifest.json"),
        serde_json::to_vec_pretty(
            &json!({"format_version":1,"requirements_version":391,"fixtures":manifest}),
        )?,
    )?;
    Ok(())
}
