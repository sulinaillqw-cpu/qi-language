# Qi frontend capabilities (`qi_frontend` v1.9.0)

The frontend (`#![forbid(unsafe_code)]`) owns source syntax, module namespaces, generic monomorphization, compile-time `const` folding, `@layout(c)` / `@repr(c)` C99 fixed-layout verification, `impl` / `interface` dynamic dispatch, first-class `policy table` BSP lowering with static dead/shadowed-rule auditing (`QI4801–QI4803`), compiler Auto-AC fusion, **reachable-function Tree-Shaking DCE (`DcePolicy::{None, PruneQiStd, EntryOnly}`, `prune_to_entry`)**, and a **bounded process-wide parsed AST cache (`prewarm_parse_cache`)**. It emits shared `lyi_hir::TypedProgram` targeting checked bytecode `v10–v16` (latest `v16`).

## Operators and strings

Boolean `!`, `&&` and `||` require Bool operands. `&&` binds above `||`, below comparisons. Both short-circuit and evaluate each executed operand once. The right operand remains type checked when execution skips it.

`==` and `!=` support matching Int, Float, Bool and String operands, and struct, enum and List values with matching type identities. Aggregate comparisons recursively compare fields or payloads. Lists compare length and ordered elements. Map comparisons compare key/value associations independently of insertion order. Different nominal types remain incompatible.

Strings accept `\r`, `\n`, `\t`, `\"`, `\\`, fixed four-digit `\uXXXX` and one-to-six-digit `\u{H...}` escapes. Fixed UTF-16 surrogate pairs decode to one scalar. Lone surrogates, incomplete escapes and values above U+10FFFF produce source diagnostics. Identifiers retain the existing ASCII vocabulary.

## Modules and imports

```text
module geometry.model
struct Point { x: Int }
fun get(point: Point) -> Int { return point.x }
```

```text
import geometry.model as model
fun main() { println(model.get(model.Point(x: 3))) }
```

The caller supplies all `QiSourceFile` inputs. `src/a/b.qi` has implicit namespace `a.b`. Dependency input `deps/geometry/src/lib.qi` has namespace `geometry.lib`. An explicit module in a dependency retains the dependency alias prefix. Imports inside a dependency first resolve within that package, then against supplied global modules. Import aliases default to the final module component. Modules have one source unit and expose their declarations. Declaration collection permits import cycles.

Direct source files without a module header keep legacy flat declarations, including their host-visible names. Root `main` and `app_main` retain their entry names. Dependency functions cannot supply a missing project entry.

Namespace-owned function names use `module.function`. Namespace-owned schema declaration names use the public `schema_type_name(Some(module), type_name)` encoding. Flat legacy types use `schema_type_name(None, type_name)`. Import aliases must first resolve to the declaring namespace. Names are recorded in artifact metadata. Artifact loading preserves recorded names. These namespace and helper operations add no shared instructions or bytecode version.

## Generic declarations

```text
struct Box<T> { value: T }
enum Maybe<T> { None
Some(T) }
fun identity<T>(value: T) -> T { return value }
fun main() {
    let boxed = Box<Int>(value: identity<Int>(3))
    let inferred = identity("text")
    let optional = Maybe<Int>::Some(boxed.value)
    match optional {
        Maybe<Int>::None => {}
        Maybe<Int>::Some(value) => { println(value) }
    }
}
```

Concrete applications are cached by declaration and complete type arguments before the shared schema is built. Function arguments can infer type parameters from literals, known local/parameter types and ordinary functions with explicit return signatures. Calls through functions with inferred returns may require explicit arguments. Nominal constructors and type annotations use explicit type arguments. Generic declarations are checked when instantiated. Shared schema rules enforce acyclic aggregate ownership and reject direct nested Lists. Function signature references can point back to the containing nominal type.

Each compilation permits at most 4096 concrete generic instances, 32 simultaneously expanding instances and 1,000,000 expansion visits. Host cooperative control is observed during expansion. Growing recursive instances terminate with QI4403. Compiler-generated `_qi_generic_type_` identifiers are reserved. Generic instance names and IDs are implementation metadata. Host APIs can expose a monomorphic source wrapper when a stable public function signature is needed.

## Immutable Map

```text
fun main() {
    let empty = Map<String,Int>()
    let values = map_put(empty, "count", 3)
    assert(map_length(empty) == 0)
    assert(map_contains(values, "count"))
    assert(map_get(values, "count", -1) == 3)
    let removed = map_remove(values, "count")
    assert(map_length(removed) == 0)
}
```

`Map<K,V>()` and `map_new<K,V>()` create empty maps. `map_length`, `map_contains`, `map_get(map, key, fallback)`, `map_put` and `map_remove` infer K/V from a known map argument, or accept explicit type arguments. `map_get` evaluates its fallback as an ordinary function argument. Keys use the language equality rules. Updating an existing key retains its position, adding a key appends it, and removal preserves the remaining order. Previous maps remain usable.

The implementation uses a nominal wrapper around a List of entries. Lookup compares up to n keys. Int, finite Float, Bool and String key specializations use a bounded native scan. Composite keys use the Qi structural comparison path. `map_length` reads the cached List length. `put` performs one immutable `list_set` or `list_append`, and a successful `remove` performs one `list_remove`. Each update copies O(n) element handles. Repeated insertion of n distinct keys requires O(n²) cumulative copying. A missing-key removal returns the original map. Map equality uses up to O(n²) key comparisons, plus nested key/value comparison costs. Runtime value, List, work, instruction, deadline and cancellation limits apply. Capacity measurements must record the workload and complete profile.

The frontend keeps Map entry construction private. Raw schema hosts that construct nominal values must preserve the Map key-uniqueness invariant, or construct maps through the typed Map operations.

The requirements-382 Int-key insertion/lookup sample completes at 10, 100 and 1000 entries under the original CLI profile of 100,000 instructions and 1,000 ms. Instruction counts are 499, 4,189 and 41,089. At 1000 entries the completed invocation records 520,532 reference copies and 503,501 stored slots. The measurement document records the exact source, old failures, complete profiles and separate SDK runs. [Map measurements](../../docs/language-reference/MAP_MEASUREMENTS.md)

## Function values and closures

```text
struct Callback { run: fun(Int) -> Int }
fun make(base: Int) -> fun(Int) -> Int {
    return fun(value: Int) { return base + value }
}
fun main() {
    let add = make(3)
    let saved = Callback(run: add)
    add = make(100)
    assert(saved.run(4) == 7)
    let callbacks = list_append(List<fun(Int) -> Int>(), saved.run)
    assert(list_get(callbacks, 0)(4) == 7)
}
```

`fun(Int, String) -> Bool` is a structural function type. `fun(Int)` and `fun(Int) -> Unit` denote the same Unit-returning signature. Function values can be returned, passed to functions and stored in struct, enum, List and Map values. Local bindings accept reassignment to the same signature. Ordinary function names and explicit generic applications such as `identity<Int>` produce function values. Fixed-signature standard-library functions and `assert` have typed adapters. Overloaded operations can be wrapped in a closure with explicit parameter types.

Closures save referenced values when created. Captures remain read-only inside the closure, and later assignments to outer locals leave the saved values intact. Parameters require types, while return types use ordinary inference. The callee expression is evaluated once before arguments, and arguments are evaluated from left to right. Captured environments remain valid after the creating function returns. The checked runtime associates each function value with its creating program and rejects cross-program use. Function-value equality produces QI4201. Function values use artifact version 13.

## Finite Float

Float literals use decimal or scientific spelling such as `1.25`, `1e3` or `1.25e-2`. Fractional spelling requires digits on both sides of the dot, preserving integer `1..3` ranges. Literal source spelling stays in the AST, and semantic analysis validates the shared `FiniteFloat` value. NaN, infinity and overflowing literals are rejected.

Arithmetic and comparisons require two Float operands. Int conversions are explicit through `int_to_float` and `float_to_int`. `float_from_string` and `float_to_string` use the shared runtime contract. Positive and negative zero compare equal. Float may appear in Lists, nominal fields, generic applications, Map keys and captures. Invalid runtime conversion, division by zero and non-finite arithmetic results produce measured runtime errors. Float is available from artifact version 12, and the current decoder preserves recorded behavior for earlier artifacts.

## Diagnostics

Application sources may use `sys_now_millis`, `sys_json_get`, `sys_http_get` and `sys_db_query`. Their signatures and host capabilities follow the shared Application services contract. These operations return `SysTimeResult`, `SysJsonResult`, `SysHttpResult` and `SysDbResult`, with `SysServiceError` error payloads and `SysHttpResponse` for HTTP success. A reference to a new operation or one of these types appends the complete service extension prelude. Old Application sources keep their original six prelude declarations and order. Text inside a string does not activate services. Ordinary Typed programs continue to require the Application profile for system operations.

QI4301 reports a missing imported module, QI4302 a duplicate module, QI4303 an alias collision, QI4304 an unavailable qualified member, and QI4305 an invalid path-derived namespace. QI4401 reports invalid generic applications or private Map representation access, QI4402 generic arity or inference failures, QI4403 expansion exhaustion, and QI4410 unsupported closure value operations. QI4202 reports an invalid finite Float literal. Existing operand, nominal type, argument and return diagnostics remain in use.
