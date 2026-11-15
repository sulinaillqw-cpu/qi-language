# Limited automated embedding

`Vm::run` and `Vm::run_function` retain their interactive behavior. Automated
hosts should use `run_with_limits` or `run_function_with_limits` and provide an
`ExecutionLimits`. No bytecode version or opcode changed.

```rust,ignore
use lyi_vm::{ExecutionLimits, Vm};
let limits = ExecutionLimits::default();
let token = limits.cancellation.clone();
// Another host thread may call token.cancel().
let result = Vm::default().run_function_with_limits(&program, "choose_trial", &args, &limits);
```

Defaults per invocation: 100,000 executed instructions, a deadline one second
after constructing the limits, 64 KiB per string, and 64 KiB buffered stdout.
Calls and backward branches share one counter. Cancellation/deadline checks run
before instructions. Reusing limits resets the instruction counter but retains
the absolute deadline and cancellation token. Create fresh limits for a new job.

Limited execution always rejects `InputLine` before reading stdin. Interactive
entry points retain stdin support. A deadline or token does not preempt an
individual instruction or arbitrary native work. String/stdout caps reduce
common growth hazards; this is not a total-memory or operating-system sandbox.
Hosts must also bound inputs, resource counts, host calls and process memory.

New diagnostics: LYI5021 instruction allowance, LYI5022 cancellation, LYI5023
deadline, LYI5024 disabled input capability, LYI5025 string/stdout byte cap.
The existing call-depth cap remains in effect. Cancellation reports an error;
no partial `VmExecution` is returned. Effects of future host services would need
their own transaction and cleanup contract.

Tests in `tests/execution_limits.rs` cover loops, cross-call accounting, limits,
cancellation, deadlines, input rejection, output growth and legacy parity.
