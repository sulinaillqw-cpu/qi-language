#![forbid(unsafe_code)]

//! Qi abstract syntax tree.
//!
//! Deliberately small: qi v0.3 admits functions, immutable `let`, assignment
//! to existing locals, `if/else`, `while`, `for-in` ranges, `break`/`continue`,
//! `return`, literals, calls, and checked integer/string operators. Anything
//! the shared lyi typed IR cannot express is kept out of the AST so the
//! frontend never promises a capability the VM cannot run.

use lyi_diagnostics::Span;

/// One parsed `src/*.qi` source unit. Module identity comes from the file
/// path, so the AST itself carries only declarations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceUnit {
    /// Project-relative source path such as `src/main.qi`.
    pub path: String,
    /// Functions declared at the top level, in source order.
    pub functions: Vec<FnDecl>,
}

/// One top-level `fun` declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FnDecl {
    /// Declared function name.
    pub name: String,
    /// Name token span, used by collision and inference diagnostics.
    pub name_span: Span,
    /// Complete declaration span, from `fun` to the closing brace.
    pub span: Span,
    /// Positional parameters in declaration order.
    pub params: Vec<Param>,
    /// Explicitly annotated return type, when present.
    pub declared_return: Option<TypeName>,
    /// Function body block.
    pub body: Block,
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypeName {
    /// Immutable UTF-8 text.
    String,
    /// Boolean truth value.
    Bool,
    /// Signed checked 64-bit integer.
    Int,
}

/// A braced block; newlines inside are statement separators.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    /// Span covering both braces.
    pub span: Span,
    /// Statements in source order.
    pub stmts: Vec<Stmt>,
}

/// One statement. `let` bindings are immutable by design; re-assignment goes
/// through the dedicated [`Stmt::Assign`] form so the distinction stays
/// visible in diagnostics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stmt {
    /// `let name = initializer`.
    Let {
        /// Binding name.
        name: String,
        /// Name token span.
        name_span: Span,
        /// Whole-statement span.
        span: Span,
        /// Initializer expression.
        value: Expr,
    },
    /// `return <expr>`; a bare `return` is rejected by sema (the shared IR
    /// has no unit-return statement).
    Return {
        /// Whole-statement span, including the keyword.
        span: Span,
        /// Returned expression, absent for unit returns.
        value: Option<Expr>,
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

/// Binary operators as spelled in source. Type rules are applied by sema:
/// Int arithmetic/comparison directly, String `+` desugared to the shared
/// stdlib concatenation call, and String `==` to the shared equality call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    /// `+`
    Add,
    /// `-`
    Sub,
    /// `*`
    Mul,
    /// `/`
    Div,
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

/// Unary operators; v0.3 admits checked integer negation only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnOp {
    /// `-`
    Neg,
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
    /// `"text"` literal with escapes already resolved.
    Str(String),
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
}
