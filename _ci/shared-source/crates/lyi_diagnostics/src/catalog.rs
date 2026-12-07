//! Static `LYI####` diagnostic reference catalog backing `lyi explain`.
//!
//! Reconstruction note (2026-10-31): the original catalog texts were lost
//! with the workspace. Codes, ordering, and the runtime entries observed in
//! verification transcripts are preserved; unseen explanation texts are
//! best-effort reconstructions from the documented contract.

/// Category band of one diagnostic reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagnosticCategory {
    /// Command-line usage and project layout.
    Usage,
    /// Lexical and syntax failures.
    Syntax,
    /// Semantic-analysis failures.
    Semantic,
    /// VM and artifact failures.
    Runtime,
    /// Unexpected toolchain states.
    Internal,
}

impl DiagnosticCategory {
    /// Stable display spelling used by `lyi explain`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Usage => "usage",
            Self::Syntax => "syntax",
            Self::Semantic => "semantic",
            Self::Runtime => "runtime",
            Self::Internal => "internal",
        }
    }
}

/// One human-readable reference entry for a stable error code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiagnosticReference {
    /// Canonical upper-case `LYI####` code.
    pub code: &'static str,
    /// Short human title.
    pub title: &'static str,
    /// Category band.
    pub category: DiagnosticCategory,
    /// What the code means.
    pub explanation: &'static str,
    /// What a user should do next.
    pub next_step: &'static str,
}

/// The complete closed catalog, in ascending code order (binary-search ready).
const DIAGNOSTIC_REFERENCES: &[DiagnosticReference] = &[
    DiagnosticReference {
        code: "LYI0001",
        title: "Invalid command usage",
        category: DiagnosticCategory::Usage,
        explanation: "The `lyi` command line was invoked with a missing, extra, or malformed operand.",
        next_step: "Run `lyi --help` for the exact command forms.",
    },
    DiagnosticReference {
        code: "LYI0002",
        title: "Missing or extra operand",
        category: DiagnosticCategory::Usage,
        explanation: "The command requires a different number of operands than were supplied.",
        next_step: "Count the operands against `lyi --help` and retry.",
    },
    DiagnosticReference {
        code: "LYI0003",
        title: "Project already exists",
        category: DiagnosticCategory::Usage,
        explanation: "`lyi new` refused to touch an existing project directory.",
        next_step: "Choose another project name or remove the existing directory yourself.",
    },
    DiagnosticReference {
        code: "LYI0004",
        title: "Unknown or malformed diagnostic code",
        category: DiagnosticCategory::Usage,
        explanation: "The supplied diagnostic reference is not an exact canonical upper-case LYI#### code, or is not in the catalog.",
        next_step: "Check the spelling and retry, for example `lyi explain LYI5007`.",
    },
    DiagnosticReference {
        code: "LYI2000",
        title: "Manifest problem",
        category: DiagnosticCategory::Usage,
        explanation: "The project manifest could not be read or validated.",
        next_step: "Check the manifest fields and retry.",
    },
    DiagnosticReference {
        code: "LYI2001",
        title: "Manifest field invalid",
        category: DiagnosticCategory::Usage,
        explanation: "A manifest field has an unsupported value.",
        next_step: "Correct the field and retry.",
    },
    DiagnosticReference {
        code: "LYI2002",
        title: "Lockfile problem",
        category: DiagnosticCategory::Usage,
        explanation: "The project lockfile is missing or inconsistent with the manifest.",
        next_step: "Regenerate the lockfile with the toolchain.",
    },
    DiagnosticReference {
        code: "LYI2003",
        title: "Project layout problem",
        category: DiagnosticCategory::Usage,
        explanation: "The project directory does not match the expected source layout.",
        next_step: "Restore the expected layout with `lyi new` as a reference.",
    },
    DiagnosticReference {
        code: "LYI2004",
        title: "Source file unreadable",
        category: DiagnosticCategory::Usage,
        explanation: "A declared source file could not be read.",
        next_step: "Check file permissions and paths.",
    },
    DiagnosticReference {
        code: "LYI2005",
        title: "Source path invalid",
        category: DiagnosticCategory::Usage,
        explanation: "A source path escaped the project root or used an unsupported shape.",
        next_step: "Keep sources under src/ with simple names.",
    },
    DiagnosticReference {
        code: "LYI2006",
        title: "Build metadata problem",
        category: DiagnosticCategory::Usage,
        explanation: "Build metadata could not be read or written.",
        next_step: "Retry the build; check disk space and permissions.",
    },
    DiagnosticReference {
        code: "LYI2007",
        title: "Project state problem",
        category: DiagnosticCategory::Usage,
        explanation: "Persistent project state is missing or malformed.",
        next_step: "Rebuild the project state from source.",
    },
    DiagnosticReference {
        code: "LYI3001",
        title: "Lexical error",
        category: DiagnosticCategory::Syntax,
        explanation: "The source contains a character or token the lexer cannot accept.",
        next_step: "Fix the highlighted character and retry.",
    },
    DiagnosticReference {
        code: "LYI3002",
        title: "Syntax error",
        category: DiagnosticCategory::Syntax,
        explanation: "The token stream does not form a valid program.",
        next_step: "Fix the highlighted location and retry.",
    },
    DiagnosticReference {
        code: "LYI3003",
        title: "Unbalanced delimiters",
        category: DiagnosticCategory::Syntax,
        explanation: "A bracket, brace, or parenthesis is missing its partner.",
        next_step: "Balance the delimiters.",
    },
    DiagnosticReference {
        code: "LYI3004",
        title: "Integer literal out of range",
        category: DiagnosticCategory::Syntax,
        explanation: "An integer literal does not fit the fixed-width Int type.",
        next_step: "Use a literal within signed 64-bit range; the minimum is -9223372036854775808.",
    },
    DiagnosticReference {
        code: "LYI3101",
        title: "Formatting failure",
        category: DiagnosticCategory::Syntax,
        explanation: "The formatter could not process the source.",
        next_step: "Fix the reported syntax error first.",
    },
    DiagnosticReference {
        code: "LYI3102",
        title: "Formatting would change semantics",
        category: DiagnosticCategory::Syntax,
        explanation: "The formatter declined a rewrite it could not prove equivalent.",
        next_step: "Adjust the source manually.",
    },
    DiagnosticReference {
        code: "LYI3103",
        title: "Format check mismatch",
        category: DiagnosticCategory::Syntax,
        explanation: "`lyi fmt --check` found files that are not canonically formatted.",
        next_step: "Run `lyi fmt` to canonicalize.",
    },
    DiagnosticReference {
        code: "LYI3104",
        title: "Format write protected",
        category: DiagnosticCategory::Syntax,
        explanation: "A formatted write failed or was refused.",
        next_step: "Check file permissions and retry.",
    },
    DiagnosticReference {
        code: "LYI3105",
        title: "Unsupported source shape",
        category: DiagnosticCategory::Syntax,
        explanation: "The formatter met a construct outside its supported grammar.",
        next_step: "Simplify the construct.",
    },
    DiagnosticReference {
        code: "LYI3106",
        title: "Zero-write guarantee violated",
        category: DiagnosticCategory::Syntax,
        explanation: "A formatting failure would have modified files; the toolchain refused.",
        next_step: "Report this as a toolchain bug.",
    },
    DiagnosticReference {
        code: "LYI3107",
        title: "Format idempotency failure",
        category: DiagnosticCategory::Syntax,
        explanation: "Formatting the output again would change it further.",
        next_step: "Report this as a toolchain bug.",
    },
    DiagnosticReference {
        code: "LYI4001",
        title: "Missing main function",
        category: DiagnosticCategory::Semantic,
        explanation: "The project declares no `main` entry function.",
        next_step: "Add `fn main() { ... }`.",
    },
    DiagnosticReference {
        code: "LYI4002",
        title: "Invalid main signature",
        category: DiagnosticCategory::Semantic,
        explanation: "`main` must take zero parameters and return Unit.",
        next_step: "Change main to the required shape.",
    },
    DiagnosticReference {
        code: "LYI4003",
        title: "Duplicate function name",
        category: DiagnosticCategory::Semantic,
        explanation: "Two functions share one name in the project namespace.",
        next_step: "Rename one of them.",
    },
    DiagnosticReference {
        code: "LYI4004",
        title: "Unknown function",
        category: DiagnosticCategory::Semantic,
        explanation: "A call names no declared function, builtin, or prelude operation.",
        next_step: "Check the spelling or declare the function.",
    },
    DiagnosticReference {
        code: "LYI4005",
        title: "Reserved name collision",
        category: DiagnosticCategory::Semantic,
        explanation: "A declaration shadows a reserved builtin or standard-library prelude name.",
        next_step: "Rename the declaration.",
    },
    DiagnosticReference {
        code: "LYI4006",
        title: "Call arity mismatch",
        category: DiagnosticCategory::Semantic,
        explanation: "A call supplies a different number of arguments than the callee declares.",
        next_step: "Match the declared parameter count.",
    },
    DiagnosticReference {
        code: "LYI4007",
        title: "Duplicate module name",
        category: DiagnosticCategory::Semantic,
        explanation: "Two source files resolve to the same module identity.",
        next_step: "Rename one source file.",
    },
    DiagnosticReference {
        code: "LYI4101",
        title: "Unknown name",
        category: DiagnosticCategory::Semantic,
        explanation: "An identifier names no visible parameter or binding.",
        next_step: "Declare the binding before reading it.",
    },
    DiagnosticReference {
        code: "LYI4102",
        title: "Type mismatch",
        category: DiagnosticCategory::Semantic,
        explanation: "An expression produces a different type than its context requires.",
        next_step: "Adjust the expression or the declared type.",
    },
    DiagnosticReference {
        code: "LYI4103",
        title: "Condition must be Bool",
        category: DiagnosticCategory::Semantic,
        explanation: "An `if` condition produced a non-Bool value.",
        next_step: "Use a comparison or Bool expression.",
    },
    DiagnosticReference {
        code: "LYI4104",
        title: "Duplicate binding",
        category: DiagnosticCategory::Semantic,
        explanation: "A `let` redeclares a name already visible in this function.",
        next_step: "Choose a fresh name.",
    },
    DiagnosticReference {
        code: "LYI4105",
        title: "Uninitialized local read",
        category: DiagnosticCategory::Semantic,
        explanation: "A local binding is read before its declaration executes.",
        next_step: "Reorder the declarations.",
    },
    DiagnosticReference {
        code: "LYI4106",
        title: "Non-unit expression statement",
        category: DiagnosticCategory::Semantic,
        explanation: "Only calls that produce no value may stand as statements.",
        next_step: "Bind the value with `let` instead.",
    },
    DiagnosticReference {
        code: "LYI4107",
        title: "If condition must be Bool",
        category: DiagnosticCategory::Semantic,
        explanation: "A structured `if/else` condition produced a non-Bool value.",
        next_step: "Use a comparison or Bool expression.",
    },
    DiagnosticReference {
        code: "LYI4108",
        title: "Missing return on some path",
        category: DiagnosticCategory::Semantic,
        explanation: "A value-returning function can reach its end without returning.",
        next_step: "Return on every reachable path.",
    },
    DiagnosticReference {
        code: "LYI4109",
        title: "Recursive call needs annotated return type",
        category: DiagnosticCategory::Semantic,
        explanation: "A recursive function's return type cannot be inferred without an annotation.",
        next_step: "Annotate the return type with `->`.",
    },
    DiagnosticReference {
        code: "LYI4110",
        title: "Invalid try container",
        category: DiagnosticCategory::Semantic,
        explanation: "`try` was applied to an expression that is not OptionInt or ResultInt.",
        next_step: "Apply try to a matching container value.",
    },
    DiagnosticReference {
        code: "LYI4111",
        title: "Invalid try return context",
        category: DiagnosticCategory::Semantic,
        explanation: "`try` is only legal in a function whose return container matches.",
        next_step: "Move try into a matching function or change the return type.",
    },
    DiagnosticReference {
        code: "LYI5001",
        title: "Unsupported bytecode version",
        category: DiagnosticCategory::Runtime,
        explanation: "The VM refused a program whose version does not match this runtime generation.",
        next_step: "Rebuild the artifact from checked source.",
    },
    DiagnosticReference {
        code: "LYI5002",
        title: "Invalid entry function",
        category: DiagnosticCategory::Runtime,
        explanation: "The entry function is missing or takes parameters.",
        next_step: "Rebuild the artifact; the entry must be zero-parameter.",
    },
    DiagnosticReference {
        code: "LYI5003",
        title: "Invalid call target",
        category: DiagnosticCategory::Runtime,
        explanation: "Bytecode called a function outside the table, or an embedding lookup missed.",
        next_step: "Rebuild the artifact from checked source.",
    },
    DiagnosticReference {
        code: "LYI5004",
        title: "Stack underflow",
        category: DiagnosticCategory::Runtime,
        explanation: "An instruction consumed more values than its frame segment holds.",
        next_step: "Rebuild the artifact from checked source.",
    },
    DiagnosticReference {
        code: "LYI5005",
        title: "Missing return",
        category: DiagnosticCategory::Runtime,
        explanation: "A non-Unit function finished without returning a value.",
        next_step: "Rebuild the artifact; every path must return.",
    },
    DiagnosticReference {
        code: "LYI5006",
        title: "Call depth exceeded",
        category: DiagnosticCategory::Runtime,
        explanation: "Recursion exceeded the fixed call-depth limit.",
        next_step: "Reduce recursion depth or restructure into a loop.",
    },
    DiagnosticReference {
        code: "LYI5007",
        title: "Assertion failed",
        category: DiagnosticCategory::Runtime,
        explanation: "`assert(false)` stopped execution at the source call site.",
        next_step: "Fix the asserted condition.",
    },
    DiagnosticReference {
        code: "LYI5008",
        title: "Assertion requires Bool",
        category: DiagnosticCategory::Runtime,
        explanation: "A malformed assert instruction consumed a non-Bool value.",
        next_step: "Rebuild the artifact from checked source.",
    },
    DiagnosticReference {
        code: "LYI5009",
        title: "Call arity mismatch at runtime",
        category: DiagnosticCategory::Runtime,
        explanation: "Bytecode called a function with the wrong argument count.",
        next_step: "Rebuild the artifact from checked source.",
    },
    DiagnosticReference {
        code: "LYI5010",
        title: "Invalid parameter index",
        category: DiagnosticCategory::Runtime,
        explanation: "Bytecode read a parameter outside the frame's parameter list.",
        next_step: "Rebuild the artifact from checked source.",
    },
    DiagnosticReference {
        code: "LYI5011",
        title: "Standard-library operand type",
        category: DiagnosticCategory::Runtime,
        explanation: "A standard-library instruction consumed a non-String operand.",
        next_step: "Rebuild the artifact from checked source.",
    },
    DiagnosticReference {
        code: "LYI5012",
        title: "Invalid local index",
        category: DiagnosticCategory::Runtime,
        explanation: "Bytecode accessed a local slot outside the frame's storage.",
        next_step: "Rebuild the artifact from checked source.",
    },
    DiagnosticReference {
        code: "LYI5013",
        title: "Uninitialized local slot",
        category: DiagnosticCategory::Runtime,
        explanation: "Bytecode read a local slot before it was stored.",
        next_step: "Rebuild the artifact from checked source.",
    },
    DiagnosticReference {
        code: "LYI5014",
        title: "Branch target out of range",
        category: DiagnosticCategory::Runtime,
        explanation: "A branch left the enclosing function's instruction range.",
        next_step: "Rebuild the artifact from checked source.",
    },
    DiagnosticReference {
        code: "LYI5015",
        title: "Branch condition requires Bool",
        category: DiagnosticCategory::Runtime,
        explanation: "A conditional branch consumed a non-Bool condition.",
        next_step: "Rebuild the artifact from checked source.",
    },
    DiagnosticReference {
        code: "LYI5016",
        title: "Integer operand required",
        category: DiagnosticCategory::Runtime,
        explanation: "A bytecode integer operation consumed a value that is not Int.",
        next_step: "Use Int operands for the operation and rebuild the artifact from checked source.",
    },
    DiagnosticReference {
        code: "LYI5017",
        title: "Checked integer arithmetic failure",
        category: DiagnosticCategory::Runtime,
        explanation: "A checked signed 64-bit integer operation failed because of division by zero or overflow.",
        next_step: "Guard the operation, use `int_checked_divide` when its ResultInt contract fits, or keep values within signed 64-bit range.",
    },
    DiagnosticReference {
        code: "LYI5018",
        title: "Invalid core-prelude operand",
        category: DiagnosticCategory::Runtime,
        explanation: "A fixed OptionInt or ResultInt core-prelude instruction received a value outside its declared contract.",
        next_step: "Use the documented OptionInt or ResultInt argument types and rebuild the artifact from checked source.",
    },
    DiagnosticReference {
        code: "LYI5019",
        title: "String character index out of range",
        category: DiagnosticCategory::Runtime,
        explanation: "A string indexing instruction addressed at or past the string's character count. Indexing is by Unicode character, not byte, and starts at zero.",
        next_step: "Check the index against `string_length` before indexing, and remember negative indexes are always out of range.",
    },
    DiagnosticReference {
        code: "LYI5020",
        title: "Invalid Unicode scalar value",
        category: DiagnosticCategory::Runtime,
        explanation: "A character-construction instruction received an Int that is not a Unicode scalar value, such as a surrogate or a value above U+10FFFF.",
        next_step: "Build characters only from valid scalar values (0 to U+10FFFF excluding U+D800 to U+DFFF), for example from `string_char_at` results.",
    },
    DiagnosticReference {
        code: "LYI5021",
        title: "Instruction budget exhausted",
        category: DiagnosticCategory::Runtime,
        explanation: "Limited execution consumed its instruction allowance across all calls and loops.",
        next_step: "Fix an unintended loop or request a justified host budget; do not reset it inside the script.",
    },
    DiagnosticReference {
        code: "LYI5022",
        title: "Execution cancelled",
        category: DiagnosticCategory::Runtime,
        explanation: "The embedding host requested cooperative cancellation before the next instruction.",
        next_step: "Treat the invocation as cancelled and release its host resources.",
    },
    DiagnosticReference {
        code: "LYI5023",
        title: "Execution deadline exceeded",
        category: DiagnosticCategory::Runtime,
        explanation: "Limited execution reached its absolute monotonic deadline.",
        next_step: "Inspect the workload and host deadline; a deadline does not forcibly preempt an individual native operation.",
    },
    DiagnosticReference {
        code: "LYI5024",
        title: "Runtime capability disabled",
        category: DiagnosticCategory::Runtime,
        explanation: "Limited automated execution attempted a disabled blocking input capability.",
        next_step: "Pass inputs explicitly through the embedding API instead of reading process stdin.",
    },
    DiagnosticReference {
        code: "LYI5025",
        title: "Execution byte limit exceeded",
        category: DiagnosticCategory::Runtime,
        explanation: "A limited invocation exceeded its configured string or buffered stdout byte limit.",
        next_step: "Keep values and output within the host allowance; this limit is not an operating-system memory sandbox.",
    },
    DiagnosticReference {
        code: "LYI5026",
        title: "Invalid floating-point operation",
        category: DiagnosticCategory::Runtime,
        explanation: "A finite Float operation produced a non-finite result, divided by zero, parsed invalid text, or exceeded the integer conversion range.",
        next_step: "Check the originating operation and its numeric inputs.",
    },
    DiagnosticReference {
        code: "LYI9000",
        title: "Internal compiler error",
        category: DiagnosticCategory::Internal,
        explanation: "The toolchain reached an unexpected internal state rather than a normal user-program diagnostic.",
        next_step: "Keep the diagnostic detail and a minimal reproducer, then report it without sharing sensitive project data.",
    },
];

/// Returns every public diagnostic reference in stable canonical-code order.
pub const fn diagnostic_references() -> &'static [DiagnosticReference] {
    DIAGNOSTIC_REFERENCES
}

/// Finds one reference by an exact canonical upper-case `LYI####` code.
///
/// The CLI intentionally owns user-input validation and unknown-code handling.
/// This function only performs a byte-for-byte catalog lookup and never trims
/// or normalizes the supplied string.
pub fn lookup(canonical_code: &str) -> Option<&'static DiagnosticReference> {
    DIAGNOSTIC_REFERENCES
        .binary_search_by(|reference| reference.code.cmp(canonical_code))
        .ok()
        .map(|index| &DIAGNOSTIC_REFERENCES[index])
}

/// Explicitly named alias for consumers that prefer a descriptive lookup API.
pub fn lookup_diagnostic_reference(canonical_code: &str) -> Option<&'static DiagnosticReference> {
    lookup(canonical_code)
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXPECTED_CODES: &[&str] = &[
        "LYI0001", "LYI0002", "LYI0003", "LYI0004", "LYI2000", "LYI2001", "LYI2002", "LYI2003",
        "LYI2004", "LYI2005", "LYI2006", "LYI2007", "LYI3001", "LYI3002", "LYI3003", "LYI3004",
        "LYI3101", "LYI3102", "LYI3103", "LYI3104", "LYI3105", "LYI3106", "LYI3107", "LYI4001",
        "LYI4002", "LYI4003", "LYI4004", "LYI4005", "LYI4006", "LYI4007", "LYI4101", "LYI4102",
        "LYI4103", "LYI4104", "LYI4105", "LYI4106", "LYI4107", "LYI4108", "LYI4109", "LYI4110",
        "LYI4111", "LYI5001", "LYI5002", "LYI5003", "LYI5004", "LYI5005", "LYI5006", "LYI5007",
        "LYI5008", "LYI5009", "LYI5010", "LYI5011", "LYI5012", "LYI5013", "LYI5014", "LYI5015",
        "LYI5016", "LYI5017", "LYI5018", "LYI5019", "LYI5020", "LYI5021", "LYI5022", "LYI5023",
        "LYI5024", "LYI5025", "LYI5026", "LYI9000",
    ];

    #[test]
    fn every_code_uses_the_exact_canonical_lyi_four_digit_format() {
        for reference in diagnostic_references() {
            assert_eq!(reference.code.len(), 7, "{}", reference.code);
            assert!(reference.code.starts_with("LYI"), "{}", reference.code);
            assert!(
                reference.code[3..]
                    .bytes()
                    .all(|byte| byte.is_ascii_digit()),
                "{}",
                reference.code
            );
        }
    }

    #[test]
    fn catalog_covers_every_expected_code_exactly_once() {
        let codes: Vec<&str> = diagnostic_references()
            .iter()
            .map(|reference| reference.code)
            .collect();
        assert_eq!(codes.len(), EXPECTED_CODES.len());
        assert_eq!(codes, EXPECTED_CODES.to_vec());
        let mut sorted = codes.clone();
        sorted.sort_unstable();
        assert_eq!(codes, sorted, "catalog must stay in binary-search order");
    }

    #[test]
    fn lookup_resolves_known_codes_and_rejects_the_rest() {
        assert_eq!(
            lookup("LYI5007").map(|reference| reference.code),
            Some("LYI5007")
        );
        assert_eq!(
            lookup("LYI5020").map(|reference| reference.code),
            Some("LYI5020")
        );
        assert_eq!(lookup("LYI0009"), None);
        assert_eq!(lookup("lyi5007"), None, "lookup is case-sensitive");
        assert_eq!(lookup(""), None);
    }
}
