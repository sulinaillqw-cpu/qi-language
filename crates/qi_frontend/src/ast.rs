#![forbid(unsafe_code)]

//! Qi abstract syntax tree.
//!
//! Deliberately small: qi v0.3 admits functions, fixed-type `let`, assignment
//! to existing locals, `if/else`, `while`, `for-in` ranges, `break`/`continue`,
//! `return`, literals, calls, and checked integer/string operators. Anything
//! the shared lyi typed IR cannot express is kept out of the AST so the
//! frontend never promises a capability the VM cannot run.

use lyi_diagnostics::Span;

/// One parsed source unit with declarations and optional namespace headers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceUnit {
    /// Project-relative source path such as `src/main.qi`.
    pub path: String,
    /// Optional explicit namespace. Direct legacy source files remain flat.
    pub module: Option<ModuleDecl>,
    /// Explicit module imports, scoped to this source unit.
    pub imports: Vec<ImportDecl>,
    /// Module-level compile-time constants (`const NAME: Type = EXPR`), in source order.
    pub consts: Vec<ConstDecl>,
    /// First-class declarative decision tables (`policy table Name(...) -> Ret { ... }`), in source order.
    pub policy_tables: Vec<PolicyTableDecl>,
    /// Functions declared at the top level, in source order.
    pub functions: Vec<FnDecl>,
    /// Nominal type declarations, in source order.
    pub types: Vec<TypeDecl>,
    /// Interface declarations (`interface Name { ... }`), in source order.
    pub interfaces: Vec<InterfaceDecl>,
    /// Inherent and interface implementation blocks (`impl ... { ... }`), in source order.
    pub impls: Vec<ImplDecl>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleDecl {
    pub name: String,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportDecl {
    pub module: String,
    pub alias: String,
    pub span: Span,
}

/// Explicit C99 / `#[repr(C)]` fixed binary layout annotation (`@layout(c)` / `@repr(c)` or `..., size = N`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StructRepr {
    /// Optional compile-time byte size assertion (`size = N`).
    pub expected_size: Option<usize>,
    pub span: Span,
}

/// One top-level compile-time constant declaration (`[pub|priv] const NAME [: Type] = EXPR`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConstDecl {
    /// Declared constant name (canonicalized during namespace resolution).
    pub name: String,
    /// Name token span.
    pub name_span: Span,
    /// Whole declaration span.
    pub span: Span,
    /// Optional explicit type annotation (`Int`, `Float`, `Bool`, `String`).
    pub ty: Option<TypeName>,
    /// Compile-time constant initializer expression.
    pub value: Expr,
    /// `true` when declared with `priv const` (module-private).
    pub is_private: bool,
}

/// Comparison operator inside one `policy table` `when` clause predicate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PolicyPredOp {
    Eq,
    Ge,
    Gt,
    Le,
    Lt,
    /// Half-open integer interval `param in lo..hi` (`[lo, hi)`).
    InRange,
}

/// One predicate inside a `policy table` rule (`param >= expr`, `param in lo..hi`, etc.).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PolicyPredicate {
    pub param: String,
    pub param_span: Span,
    pub op: PolicyPredOp,
    pub rhs: Expr,
    /// Upper exclusive bound for `PolicyPredOp::InRange`.
    pub rhs_end: Option<Expr>,
    pub span: Span,
}

/// One ordered rule row inside a `policy table`: `when pred1, pred2 => result_expr`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PolicyRuleDecl {
    pub span: Span,
    pub predicates: Vec<PolicyPredicate>,
    pub result: Expr,
}

/// First-class declarative decision table (`[pub|priv] policy table Name(p: Int, ...) -> Ret { ... }`).
///
/// Statically audited at compile time for empty ranges (`QI4801`), shadowed/dead rules
/// (`QI4802`), and missing fallback arms (`QI4803`), then compiled to an `O(log R)`
/// balanced BSP decision tree function eligible for unboxed native Frame JIT.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PolicyTableDecl {
    pub name: String,
    pub name_span: Span,
    pub span: Span,
    pub params: Vec<Param>,
    pub return_type: TypeName,
    pub rules: Vec<PolicyRuleDecl>,
    pub default_result: Option<(Expr, Span)>,
    pub is_private: bool,
}

/// One nominal aggregate declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeDecl {
    pub name: String,
    pub name_span: Span,
    pub type_params: Vec<TypeParam>,
    pub kind: TypeDeclKind,
    /// `true` when declared with `priv struct` / `priv enum` (module-private).
    pub is_private: bool,
    /// Optional fixed C-ABI binary layout (`@repr(c)` / `@repr(c, size = N)`).
    pub repr: Option<StructRepr>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeDeclKind {
    Struct(Vec<FieldDecl>),
    Enum(Vec<VariantDecl>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldDecl {
    pub name: String,
    pub span: Span,
    pub ty: TypeName,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VariantDecl {
    pub name: String,
    pub span: Span,
    pub payloads: Vec<TypeName>,
}

/// One method signature inside an `interface` declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterfaceMethodDecl {
    pub name: String,
    pub name_span: Span,
    pub span: Span,
    pub has_self: bool,
    pub params: Vec<Param>,
    pub declared_return: Option<TypeName>,
}

/// Runtime-polymorphic interface declaration (`interface Name { fun m(self, ...) -> Ret }`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterfaceDecl {
    pub name: String,
    pub name_span: Span,
    pub span: Span,
    pub methods: Vec<InterfaceMethodDecl>,
    pub is_private: bool,
}

/// One method inside an `impl` block (either instance method with `self` or static method).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImplMethodDecl {
    pub has_self: bool,
    pub self_span: Option<Span>,
    pub decl: FnDecl,
}

/// Inherent (`impl Type { ... }`) or interface (`impl Iface for Type { ... }`) implementation block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImplDecl {
    pub span: Span,
    pub interface_name: Option<(String, Span)>,
    pub target_name: String,
    pub target_span: Span,
    pub methods: Vec<ImplMethodDecl>,
}

/// One top-level `fun` declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FnDecl {
    /// Declared function name.
    pub name: String,
    /// Name token span, used by collision and inference diagnostics.
    pub name_span: Span,
    /// Explicit template parameters, instantiated before shared HIR typing.
    pub type_params: Vec<TypeParam>,
    /// Complete declaration span, from `fun` to the closing brace.
    pub span: Span,
    /// Positional parameters in declaration order.
    pub params: Vec<Param>,
    /// Explicitly annotated return type, when present.
    pub declared_return: Option<TypeName>,
    /// Function body block.
    pub body: Block,
    /// `true` when declared with `priv fun` (module-private).
    pub is_private: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeParam {
    pub name: String,
    pub span: Span,
}

/// One `name: Type` parameter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Param {
    /// Parameter name.
    pub name: String,
    /// Name token span.
    pub span: Span,
    /// Annotated parameter type.
    pub ty: TypeName,
}

/// The closed qi type vocabulary; mirrors `lyi_hir::Type` scalar variants.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeName {
    /// A structural callable signature. An omitted return type denotes Unit.
    Function {
        parameters: Vec<TypeName>,
        return_type: Option<Box<TypeName>>,
        span: Span,
    },
    Float,
    Applied {
        name: String,
        name_span: Span,
        args: Vec<TypeName>,
        span: Span,
    },
    /// Closed built-in sequence constructor; not user-defined generics.
    List {
        element: Box<TypeName>,
        span: Span,
    },
    /// Bounded fixed-size C99 POD scalar array (`[Float; 8]`, `[Int; 16]`, `[Bool; N]`).
    FixedArray {
        element: Box<TypeName>,
        len: usize,
        span: Span,
    },
    /// Immutable UTF-8 text.
    String,
    /// Boolean truth value.
    Bool,
    /// Signed checked 64-bit integer.
    Int,
    /// A source-spanned nominal reference, resolved across all units.
    Named {
        name: String,
        span: Span,
    },
}

/// A braced block; newlines inside are statement separators.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    /// Span covering both braces.
    pub span: Span,
    /// Statements in source order.
    pub stmts: Vec<Stmt>,
}

/// One statement. `let` bindings have fixed types and may be reassigned
/// through the dedicated [`Stmt::Assign`] form so the distinction stays
/// visible in diagnostics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stmt {
    /// Exhaustive enum statement; each arm owns a separate lexical scope.
    Match {
        span: Span,
        scrutinee: Expr,
        arms: Vec<MatchArm>,
    },
    /// `let name [: Type] = initializer`.
    Let {
        /// Binding name.
        name: String,
        /// Name token span.
        name_span: Span,
        /// Optional explicit type annotation.
        ty: Option<TypeName>,
        /// Whole-statement span.
        span: Span,
        /// Initializer expression.
        value: Expr,
    },
    /// `return <expr>`; a bare `return` is permitted in Unit functions.
    Return {
        /// Whole-statement span, including the keyword.
        span: Span,
        /// Returned expression, absent for a bare return.
        value: Option<Expr>,
    },
    /// Internal tail-value yield inside a value-returning `if` / `match` expression
    /// (`ExprKind::ValueBlock`), assigning into the expression's temporary result slot
    /// while keeping `return`, `?`, `break`, `continue`, and outer mutations in the
    /// enclosing function.
    Yield {
        /// Span of the yielded expression.
        span: Span,
        /// Expression producing the branch value.
        value: Expr,
    },
    /// `if <cond> { } else { }`; `else if` desugars to a nested block.
    If {
        /// Whole-statement span.
        span: Span,
        /// Boolean condition expression.
        cond: Expr,
        /// Taken when the condition holds.
        then_block: Block,
        /// Taken otherwise, when present.
        else_block: Option<Block>,
    },
    /// `while <cond> { }`; the condition is re-evaluated before every pass.
    /// Lowers to the shared loop statement and its backward-branch shape.
    While {
        /// Whole-statement span.
        span: Span,
        /// Boolean condition expression.
        cond: Expr,
        /// Loop body block.
        body: Block,
    },
    /// `for 名字 in 起点..终点 { }`： exclusive range sugar. Desugars to
    /// `let 名字 = 起点; while 名字 < 终点 { body; 名字 = 名字 + 1 }`; a
    /// `continue` inside the body is rewritten to bump the variable first.
    For {
        /// Whole-statement span.
        span: Span,
        /// Loop variable name.
        var: String,
        /// Variable token span.
        var_span: Span,
        /// Inclusive start expression (evaluated once).
        start: Expr,
        /// Exclusive end expression (re-evaluated every iteration).
        end: Expr,
        /// Loop body block.
        body: Block,
    },
    /// `for var in iterable { ... }`: element-wise iteration over a `List<T>`.
    ForEach {
        /// Whole-statement span.
        span: Span,
        /// Loop element binding name.
        var: String,
        /// Element binding token span.
        var_span: Span,
        /// List expression evaluated once before the loop.
        iterable: Expr,
        /// Loop body block.
        body: Block,
    },
    /// `break`: leaves the innermost enclosing loop.
    Break {
        /// Whole-statement span.
        span: Span,
    },
    /// `continue`: skips to the innermost enclosing loop's next iteration.
    Continue {
        /// Whole-statement span.
        span: Span,
    },
    /// `name = value`: assigns an existing local binding. Parameters stay
    /// immutable. Lowers as a re-store of the same shared-IR local slot.
    Assign {
        /// Whole-statement span.
        span: Span,
        /// Assigned name.
        name: String,
        /// Name token span.
        name_span: Span,
        /// Right-hand side value.
        value: Expr,
    },
    /// A bare expression statement; sema requires a unit-valued call.
    Expr {
        /// Whole-statement span.
        span: Span,
        /// The expression itself.
        expr: Expr,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchArm {
    pub span: Span,
    pub pattern: MatchPattern,
    pub guard: Option<Expr>,
    pub body: Block,
    /// True for the compiler-generated fallback arm of `if let` so an
    /// exhaustive pattern (e.g. a 1-variant enum) does not fail with QI4104.
    pub synthetic_fallback: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MatchPattern {
    Variant {
        ty: String,
        ty_span: Span,
        type_args: Vec<TypeName>,
        variant: String,
        variant_span: Span,
        bindings: Option<Vec<(String, Span)>>,
    },
    Int(i64),
    Str(String),
    Bool(bool),
    Wildcard,
}

/// Binary operators as spelled in source. Type rules are applied by sema:
/// Int arithmetic/comparison directly, String `+` desugared to the shared
/// stdlib concatenation call, and String `==` to the shared equality call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    /// Short-circuit Boolean conjunction.
    And,
    /// Short-circuit Boolean disjunction.
    Or,
    /// `+`
    Add,
    /// `-`
    Sub,
    /// `*`
    Mul,
    /// `/`
    Div,
    /// `%`
    Rem,
    /// `&`
    BitAnd,
    /// `|`
    BitOr,
    /// `^`
    BitXor,
    /// `<<`
    Shl,
    /// `>>`
    Shr,
    /// `<`
    Lt,
    /// `<=`
    Le,
    /// `>`
    Gt,
    /// `>=`
    Ge,
    /// `==`
    Eq,
    /// `!=`
    Ne,
}

/// Checked integer negation and Boolean negation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnOp {
    /// Boolean negation.
    Not,
    /// `-`
    Neg,
    /// `~`
    BitNot,
}

/// A source-spanned expression.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expr {
    /// Complete expression span.
    pub span: Span,
    /// Expression shape.
    pub kind: ExprKind,
}

/// Expression variants admitted by qi v0.3.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExprKind {
    /// Decimal/scientific source spelling, validated as finite during typing.
    Float(String),
    /// Explicit generic call or nominal constructor application.
    Specialize {
        type_args: Vec<TypeName>,
        value: Box<Expr>,
    },
    /// A function value with immutable captures taken when it is created.
    Closure {
        params: Vec<Param>,
        declared_return: Option<TypeName>,
        body: Block,
    },
    /// Explicitly typed empty sequence, `List<T>()`.
    ListNew { ty: TypeName },
    /// Non-empty list literal `[a, b, c]`; resolved to `ListInit` (or fixed POD array) during specialization.
    ListLiteral { elements: Vec<Expr> },
    /// Bounded fixed-size scalar array repeat literal `[val; N]`.
    FixedArrayRepeat { value: Box<Expr>, len: usize },
    /// Monomorphized flat list literal lowered iteratively in semantic analysis.
    ListInit { ty: Box<TypeName>, elements: Vec<Expr> },
    /// Non-empty map literal `Map { k1: v1, k2: v2 }`; resolved to `MapInit` during specialization.
    MapLiteral { entries: Vec<(Expr, Expr)> },
    /// Monomorphized flat map literal lowered iteratively in semantic analysis.
    MapInit(Box<MapInitExpr>),
    /// Named arguments retain their source evaluation order.
    /// Optional `..base` struct update fills omitted fields from `base` (evaluated once).
    StructConstruct {
        name: String,
        name_span: Span,
        fields: Vec<(String, Span, Expr)>,
        base: Option<Box<Expr>>,
    },
    FieldRead {
        value: Box<Expr>,
        field: String,
        field_span: Span,
    },
    EnumConstruct {
        name: String,
        name_span: Span,
        variant: String,
        variant_span: Span,
        payloads: Option<Vec<Expr>>,
    },
    /// `"text"` literal with escapes already resolved.
    Str(String),
    /// Formatted string literal `f"hello {expr}"`.
    FormatString { parts: Vec<FormatPart> },
    /// `123` literal, always in `i64` range after parser normalization.
    Int(i64),
    /// `true` or `false`.
    Bool(bool),
    /// Variable read; resolved by sema to a parameter or local.
    Ident(String),
    /// `callee(arg, ...)`; callee is always a plain name in v0.
    Call {
        /// Callee name.
        callee: String,
        /// Callee name span.
        callee_span: Span,
        /// Arguments in source order.
        args: Vec<Expr>,
    },
    /// Calls the value of an arbitrary expression, evaluated before arguments.
    Invoke { callee: Box<Expr>, args: Vec<Expr> },
    /// One unary operation.
    Unary {
        /// The operator.
        op: UnOp,
        /// The operand.
        expr: Box<Expr>,
    },
    /// One binary operation.
    Binary {
        /// The operator.
        op: BinOp,
        /// Left operand.
        left: Box<Expr>,
        /// Right operand.
        right: Box<Expr>,
    },
    /// Postfix `?` error/option propagation (`expr?`).
    Try {
        /// Operand yielding `Result<T, E>`, `Option<T>`, `ResultInt`, `OptionInt`,
        /// or a compatible `Ok`/`Err` or `Some`/`None` enum.
        expr: Box<Expr>,
    },
    /// Value-returning control-flow expression (`if ... else ...`, `match ...`) whose
    /// branches terminate in `Stmt::Yield` (or diverge via `return`/`break`/`continue`),
    /// lowered inline inside the enclosing function without an isolated IIFE closure.
    ValueBlock {
        /// Block containing the desugared `Stmt::If` or `Stmt::Match`.
        block: Block,
    },
}

/// Monomorphized flat map literal payload, boxed to keep `ExprKind` compact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapInitExpr {
    pub ty: TypeName,
    pub map_new: String,
    pub map_put: String,
    pub entries: Vec<(Expr, Expr)>,
}

/// One segment of a formatted string expression (`f"..."`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormatPart {
    Literal(String),
    Expr(Expr),
}
