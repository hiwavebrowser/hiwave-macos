//! Dynamic function compilation for `Function`, `GeneratorFunction`, `AsyncFunction`, and `AsyncGeneratorFunction`
//! (ECMA-262 §20.2.1.1.1 CreateDynamicFunction).
use super::*;

/// The four ECMAScript dynamic function constructor kinds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DynamicFunctionKind {
    Normal,
    Generator,
    Async,
    AsyncGenerator,
}

impl DynamicFunctionKind {
    fn prefix(self) -> &'static str {
        match self {
            DynamicFunctionKind::Normal => "function",
            DynamicFunctionKind::Generator => "function*",
            DynamicFunctionKind::Async => "async function",
            DynamicFunctionKind::AsyncGenerator => "async function*",
        }
    }

    fn matches_expr(self, e: &Expression) -> bool {
        match (self, e) {
            (DynamicFunctionKind::Normal, Expression::FunctionExpression(_))
            | (DynamicFunctionKind::Generator, Expression::GeneratorExpression(_))
            | (DynamicFunctionKind::Async, Expression::AsyncFunctionExpression(_))
            | (DynamicFunctionKind::AsyncGenerator, Expression::AsyncGeneratorExpression(_)) => true,
            _ => false,
        }
    }
}

/// Verifies `wrapped` parses as a single parenthesized function expression of `kind` with no trailing statements.
fn validate_single_fn(kind: DynamicFunctionKind, wrapped: &str, stack: usize) -> R {
    let mut interner = Interner::new();
    let mut parser = Parser::new(Source::from_bytes(wrapped));
    parser.set_stack_budget(stack);
    parser.set_regexp_by_caller();
    let (mut script, _) = parser
        .parse_script_unanalyzed(&mut interner)
        .map_err(|e| if e.is_stack_overflow() { CompileError::TooDeep } else { CompileError::Syntax(e.to_string()) })?;
    let stmts = script.statements().statements();
    if stmts.len() != 1 {
        return Err(CompileError::Syntax("Unexpected token in Function constructor".to_owned()));
    }
    let StatementListItem::Statement(stmt) = &stmts[0] else {
        return Err(CompileError::Syntax("Unexpected declaration in Function constructor".to_owned()));
    };
    let Statement::Expression(Expression::Parenthesized(p)) = stmt.as_ref() else {
        return Err(CompileError::Syntax("Unexpected syntax in Function constructor".to_owned()));
    };
    if !kind.matches_expr(p.expression()) {
        return Err(CompileError::Syntax("Unexpected function kind in Function constructor".to_owned()));
    }
    regexp::check_all(&interner, &script)?;
    script
        .analyze_scope(&Scope::new_global(), &interner)
        .map_err(|e| CompileError::Syntax(e.to_owned()))?;
    Ok(())
}

/// Compiles a dynamic function script that evaluates to the freshly created function object, with `name = "anonymous"`
/// (without binding `anonymous` inside the function body) and spec-exact `source` text for `Function.prototype.toString`.
pub fn compile_dynamic_function(kind: DynamicFunctionKind, params: &str, body: &str, stack: usize) -> R<Rc<Function>> {
    let prefix = kind.prefix();
    // Validate parameters and body separately so braces/comments cannot leak across the boundary.
    validate_single_fn(kind, &format!("({prefix}({params}\n) {{\n}})"), stack)?;
    validate_single_fn(kind, &format!("({prefix}() {{\n{body}\n}})"), stack)?;
    let wrapped = format!("({prefix}({params}\n) {{\n{body}\n}})");
    validate_single_fn(kind, &wrapped, stack)?;
    let mut main = compile_script(&wrapped, stack)?;
    let source_text = format!("{prefix} anonymous({params}\n) {{\n{body}\n}}");
    let source_len = source_text.len() as u32;
    let source_rc: Rc<str> = Rc::from(source_text);
    if let Some(inner_rc) = Rc::make_mut(&mut main).functions.get_mut(0) {
        let inner = Rc::make_mut(inner_rc);
        inner.name = "anonymous".to_owned();
        inner.source = Some((source_rc, 0, source_len));
    }
    Ok(main)
}
