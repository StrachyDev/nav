// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Name resolution: replaces every name of the parsed script by what it
//! refers to, and decides which variables closures capture.
//!
//! Scopes follow JavaScript: a block, a loop and a function body each open
//! one, a `let` or `const` is visible in its whole block (it is declared when
//! the block is entered, in its temporal dead zone until its declaration
//! runs), and a function declared directly in a body exists from the start
//! of that body. The rules that keep the subset exact:
//!
//! - a function that reads a variable before its declaration has run, in its
//!   own body, is rejected: JavaScript would throw;
//! - a closure may refer to a variable declared later in an enclosing scope,
//!   as code often does; the variable is captured, and reading it before its
//!   declaration has run throws the `ReferenceError` JavaScript throws;
//! - a variable used by a nested function is marked captured: it lives in a
//!   cell, created each time its scope is entered, that the closures share;
//! - a variable of the script's outermost scope used by a function is
//!   global: one cell for the whole run, so that functions declared at the
//!   top level capture nothing and can be called directly;
//! - names that are declared nowhere would be globals of the browser, which
//!   the subset does not have yet.

use std::sync::Arc;

use crate::ast::{
    Capture, Class, DeclarationKind, Expr, FuncId, Function, FunctionKind, Home, Ident, Intrinsic,
    Key, LocalId, NEW_TARGET, RealmDeclaration, SCRIPT, Script, Stmt, UnaryOp, Var,
};
use crate::builtins::Global;
use crate::parser::UNSUPPORTED_GLOBALS;
use crate::{Error, ErrorKind};

pub(crate) fn resolve(script: &mut Script, source: &str) -> Result<(), Error> {
    let mut resolver = Resolver {
        source,
        functions: &mut script.functions,
        stack: Vec::new(),
        open: false,
        realm: Vec::new(),
        mapped: Vec::new(),
        assigned_params: Vec::new(),
        assigning: false,
    };
    resolver.function(SCRIPT)?;
    resolver.check_mapped()
}

/// Resolves a script of a realm, whose other scripts may read and write
/// its outermost declarations, and declare the names it does not: every
/// outermost declaration lives in a cell the realm provides, functions
/// reach them through captures, and an undeclared name is looked up in
/// the realm when it runs. The declarations are listed in `script.realm`.
pub(crate) fn resolve_open(script: &mut Script, source: &str) -> Result<(), Error> {
    let mut resolver = Resolver {
        source,
        functions: &mut script.functions,
        stack: Vec::new(),
        open: true,
        realm: Vec::new(),
        mapped: Vec::new(),
        assigned_params: Vec::new(),
        assigning: false,
    };
    resolver.function(SCRIPT)?;
    resolver.check_mapped()?;
    let realm = std::mem::take(&mut resolver.realm);
    for declaration in &realm {
        script.functions[SCRIPT].captured[declaration.local] = true;
    }
    script.realm = realm;
    Ok(())
}

#[derive(Clone, Copy)]
enum Target {
    Local(LocalId),
    /// A function declared at the top level of the script.
    TopFunction(FuncId),
}

struct Binding {
    name: Arc<str>,
    target: Target,
    constant: bool,
    /// Whether its declaration has run, as far as the code of its own
    /// function can tell.
    initialized: bool,
}

#[derive(Default)]
struct Scope {
    bindings: Vec<Binding>,
    /// The outermost scope of the script, whose captured variables are
    /// global.
    outermost: bool,
}

/// A function being resolved.
struct Frame {
    func: FuncId,
    arrow: bool,
    scopes: Vec<Scope>,
}

/// What a name refers to.
enum Found {
    Var(Var),
    Function(FuncId),
    Global(Global),
    /// Declared nowhere: reading it throws, or, in a realm, looks it up.
    Unbound,
    /// A `let` or `const` read before its declaration ran.
    Uninitialized,
}

/// What an assignment to a name writes.
enum Assignable {
    Var(Var),
    Constant,
    Uninitialized,
    /// A global of the realm the script does not declare.
    Realm,
}

fn constant_assignment() -> Expr {
    Expr::Fail(Arc::from("TypeError: Assignment to constant variable."))
}

fn uninitialized(name: &str) -> Expr {
    Expr::Fail(Arc::from(format!(
        "ReferenceError: Cannot access '{name}' before initialization"
    )))
}

/// The names `var` declares in `stmts`, outside nested functions.
fn var_names(stmts: &[Stmt], names: &mut Vec<(Arc<str>, usize)>) {
    for stmt in stmts {
        match stmt {
            Stmt::Var(declared) => {
                for (ident, _) in declared {
                    if !names.iter().any(|(name, _)| *name == ident.name) {
                        names.push((Arc::clone(&ident.name), ident.offset));
                    }
                }
            }
            Stmt::If {
                then, otherwise, ..
            } => {
                var_names(then, names);
                var_names(otherwise, names);
            }
            Stmt::While { body, .. }
            | Stmt::Block(body)
            | Stmt::Sequence(body)
            | Stmt::Labeled { body, .. } => {
                var_names(body, names);
            }
            Stmt::For { init, body, .. } => {
                var_names(init, names);
                var_names(body, names);
            }
            Stmt::Switch { cases, .. } => {
                for (_, body) in cases {
                    var_names(body, names);
                }
            }
            Stmt::Try {
                body,
                handler,
                finalizer,
                ..
            } => {
                var_names(body, names);
                for part in [handler, finalizer].into_iter().flatten() {
                    var_names(part, names);
                }
            }
            _ => {}
        }
    }
}

struct Resolver<'a> {
    source: &'a str,
    functions: &'a mut Vec<Function>,
    stack: Vec<Frame>,
    /// Whether the script runs in a realm: see [`resolve_open`].
    open: bool,
    /// The declarations of the outermost scope, in a realm.
    realm: Vec<RealmDeclaration>,
    /// The sloppy functions with plain parameters whose `arguments` is
    /// read, where they read it: see [`Resolver::arguments`].
    mapped: Vec<(FuncId, usize)>,
    /// The functions that assign one of their parameters.
    assigned_params: Vec<FuncId>,
    /// Whether the name being looked up is being assigned.
    assigning: bool,
}

impl Resolver<'_> {
    fn error(&self, kind: ErrorKind, message: impl Into<String>, offset: usize) -> Error {
        Error::at(kind, message, self.source, offset)
    }

    fn function_mut(&mut self, func: FuncId) -> Result<&mut Function, Error> {
        self.functions
            .get_mut(func)
            .ok_or_else(|| Error::new(ErrorKind::Internal, "a function is missing"))
    }

    fn new_local(&mut self, func: FuncId, name: Arc<str>) -> Result<LocalId, Error> {
        let function = self.function_mut(func)?;
        function.locals.push(name);
        function.captured.push(false);
        Ok(function.locals.len() - 1)
    }

    fn frame(&mut self) -> Result<&mut Frame, Error> {
        self.stack
            .last_mut()
            .ok_or_else(|| Error::new(ErrorKind::Internal, "no function to resolve in"))
    }

    fn scope(&mut self) -> Result<&mut Scope, Error> {
        self.frame()?
            .scopes
            .last_mut()
            .ok_or_else(|| Error::new(ErrorKind::Internal, "no scope to declare in"))
    }

    fn function(&mut self, id: FuncId) -> Result<(), Error> {
        let parent = self.stack.last().map(|frame| frame.func);
        let function = self.function_mut(id)?;
        function.parent = parent;
        let kind = function.kind;
        let binds_own_name = function.binds_own_name;
        let name = Arc::clone(&function.name);
        let params = function.param_names.clone();
        let mut body = std::mem::take(&mut function.body);

        self.stack.push(Frame {
            func: id,
            arrow: kind == FunctionKind::Arrow,
            scopes: vec![Scope::default()],
        });
        let result = self.function_body(id, binds_own_name, name, &params, &mut body);
        self.stack.pop();
        self.function_mut(id)?.body = body;
        result
    }

    fn function_body(
        &mut self,
        id: FuncId,
        binds_own_name: bool,
        name: Arc<str>,
        params: &[(Arc<str>, usize)],
        body: &mut Vec<Stmt>,
    ) -> Result<(), Error> {
        // Parameters and the declarations of the body share one scope; the
        // name of a named function expression is bound outside it.
        self.frame()?.scopes.push(Scope {
            bindings: Vec::new(),
            outermost: id == SCRIPT,
        });
        for (param, _) in params {
            let local = self.new_local(id, Arc::clone(param))?;
            self.scope()?.bindings.push(Binding {
                name: Arc::clone(param),
                target: Target::Local(local),
                constant: false,
                initialized: true,
            });
        }
        // A derived constructor has `this` from `super()` on: in a cell,
        // empty until then, which is what reading it too early finds.
        if self.function_mut(id)?.kind == FunctionKind::DerivedConstructor {
            let this = self.new_local(id, Arc::from("this"))?;
            let function = self.function_mut(id)?;
            function.this_local = Some(this);
            function.captured[this] = true;
            let new_target = self.new_local(id, Arc::from(NEW_TARGET))?;
            self.function_mut(id)?.new_target_local = Some(new_target);
            self.scope()?.bindings.push(Binding {
                name: Arc::from(NEW_TARGET),
                target: Target::Local(new_target),
                constant: true,
                initialized: true,
            });
        }
        if binds_own_name {
            let local = self.new_local(id, Arc::clone(&name))?;
            self.function_mut(id)?.self_local = Some(local);
            self.frame()?.scopes[0].bindings.push(Binding {
                name,
                target: Target::Local(local),
                // Assigning it is ignored or throws; rejected here.
                constant: true,
                initialized: true,
            });
        }
        // `var` declarations belong to the whole function, initialised to
        // `undefined` on entry; a parameter of the same name is the same
        // variable.
        let mut names = Vec::new();
        var_names(body, &mut names);
        let mut vars = Vec::new();
        for (var, offset) in names {
            let existing = self
                .scope()?
                .bindings
                .iter()
                .any(|binding| binding.name == var);
            if existing {
                continue;
            }
            let local = self.new_local(id, Arc::clone(&var))?;
            self.scope()?.bindings.push(Binding {
                name: Arc::clone(&var),
                target: Target::Local(local),
                constant: false,
                initialized: true,
            });
            vars.push((local, var, offset));
        }
        self.statements_with(body, vars)
    }

    /// Resolves a list of statements in a scope opened by the caller.
    fn statements(&mut self, stmts: &mut Vec<Stmt>) -> Result<(), Error> {
        self.statements_with(stmts, Vec::new())
    }

    /// Like [`Resolver::statements`], with the `var` slots of a function
    /// body, which get cells and `undefined` before anything runs.
    fn statements_with(
        &mut self,
        stmts: &mut Vec<Stmt>,
        vars: Vec<(LocalId, Arc<str>, usize)>,
    ) -> Result<(), Error> {
        let mut declared: Vec<LocalId> = vars.iter().map(|(local, _, _)| *local).collect();
        let mut hoisted = Vec::new();
        for stmt in stmts.iter() {
            self.predeclare(stmt, &mut declared, &mut hoisted)?;
        }
        for stmt in stmts.iter_mut() {
            self.stmt(stmt)?;
        }
        stmts.retain(|stmt| !matches!(stmt, Stmt::FunctionDecl { .. }));
        let global = self.stack.len() == 1
            && self
                .stack
                .last()
                .is_some_and(|frame| frame.scopes.last().is_some_and(|scope| scope.outermost));
        let realm = global && self.open;
        if realm {
            self.realm_declarations(&vars, &hoisted)?;
        }
        let mut prologue = Vec::new();
        if !declared.is_empty() {
            prologue.push(Stmt::Enter {
                locals: declared,
                global,
            });
        }
        // The compiler's own names stay in the script.
        for (local, name, offset) in vars
            .into_iter()
            .filter(|(_, name, _)| !realm || name.starts_with('%'))
        {
            prologue.push(Stmt::Declare {
                target: Ident {
                    name,
                    offset,
                    var: Some(Var::Local(local)),
                },
                constant: false,
                init: Some(Expr::Literal(crate::value::Value::Undefined)),
            });
        }
        for (local, func, offset) in hoisted {
            let name = Arc::clone(&self.function_mut(func)?.name);
            prologue.push(Stmt::Declare {
                target: Ident {
                    name,
                    offset,
                    var: Some(Var::Local(local)),
                },
                constant: false,
                init: Some(Expr::Function(func)),
            });
        }
        stmts.splice(0..0, prologue);
        Ok(())
    }

    /// Lists the declarations of the script's outermost scope, which the
    /// realm makes global: the `var` and function declarations, and the
    /// other bindings of the scope, lexical. Refuses a name the engine
    /// provides as a global, which a declaration would shadow.
    fn realm_declarations(
        &mut self,
        vars: &[(LocalId, Arc<str>, usize)],
        hoisted: &[(LocalId, FuncId, usize)],
    ) -> Result<(), Error> {
        let mut declarations = Vec::new();
        for binding in &self.scope()?.bindings {
            let Target::Local(local) = binding.target else {
                continue;
            };
            if binding.name.starts_with('%') {
                continue;
            }
            let kind = if vars.iter().any(|(var, _, _)| *var == local) {
                DeclarationKind::Var
            } else if hoisted.iter().any(|(function, _, _)| *function == local) {
                DeclarationKind::Function
            } else if binding.constant {
                DeclarationKind::Const
            } else {
                DeclarationKind::Let
            };
            declarations.push((Arc::clone(&binding.name), local, kind));
        }
        for (name, local, kind) in declarations {
            if Global::from_name(&name).is_some() || UNSUPPORTED_GLOBALS.contains(&&*name) {
                let offset = vars
                    .iter()
                    .find(|(var, _, _)| *var == local)
                    .map_or(0, |(_, _, offset)| *offset);
                return Err(self.error(
                    ErrorKind::Unsupported,
                    format!("declaring the global `{name}` of the engine is not supported yet"),
                    offset,
                ));
            }
            self.realm.push(RealmDeclaration { name, local, kind });
        }
        Ok(())
    }

    /// Whether the innermost function is strict.
    fn strict(&mut self) -> Result<bool, Error> {
        let func = self.frame()?.func;
        Ok(self.function_mut(func)?.strict)
    }

    /// Resolves a list of statements in a scope of its own.
    fn block(&mut self, stmts: &mut Vec<Stmt>) -> Result<(), Error> {
        self.frame()?.scopes.push(Scope::default());
        let result = self.statements(stmts);
        self.frame()?.scopes.pop();
        result
    }

    /// Declares in the current scope what `stmt` declares there, before any
    /// statement of the scope is resolved.
    fn predeclare(
        &mut self,
        stmt: &Stmt,
        declared: &mut Vec<LocalId>,
        hoisted: &mut Vec<(LocalId, FuncId, usize)>,
    ) -> Result<(), Error> {
        match stmt {
            Stmt::Declare {
                target, constant, ..
            } => {
                self.check_new_name(&target.name, target.offset)?;
                let func = self.frame()?.func;
                let local = self.new_local(func, Arc::clone(&target.name))?;
                self.scope()?.bindings.push(Binding {
                    name: Arc::clone(&target.name),
                    target: Target::Local(local),
                    constant: *constant,
                    initialized: false,
                });
                declared.push(local);
            }
            Stmt::FunctionDecl { func, offset } => {
                let name = Arc::clone(&self.function_mut(*func)?.name);
                self.check_new_name(&name, *offset)?;
                let frame_func = self.frame()?.func;
                let outermost = self.scope()?.outermost;
                let target = if frame_func == SCRIPT && outermost && !self.open {
                    self.function_mut(*func)?.top_level = true;
                    Target::TopFunction(*func)
                } else {
                    let local = self.new_local(frame_func, Arc::clone(&name))?;
                    declared.push(local);
                    hoisted.push((local, *func, *offset));
                    Target::Local(local)
                };
                self.scope()?.bindings.push(Binding {
                    name,
                    target,
                    constant: false,
                    initialized: true,
                });
            }
            Stmt::Sequence(stmts) => {
                for stmt in stmts {
                    self.predeclare(stmt, declared, hoisted)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn check_new_name(&mut self, name: &str, offset: usize) -> Result<(), Error> {
        let scope = self.scope()?;
        if let Some(binding) = scope.bindings.iter().find(|binding| &*binding.name == name) {
            let both_functions = matches!(binding.target, Target::TopFunction(_));
            return Err(if both_functions {
                self.error(
                    ErrorKind::Unsupported,
                    format!("`{name}` is declared twice"),
                    offset,
                )
            } else {
                self.error(
                    ErrorKind::Syntax,
                    format!("`{name}` is already declared"),
                    offset,
                )
            });
        }
        Ok(())
    }

    /// Marks the declaration of `name` in the current scope as run, and
    /// returns its slot.
    fn initialize(&mut self, name: &str) -> Result<LocalId, Error> {
        let scope = self.scope()?;
        let Some(binding) = scope
            .bindings
            .iter_mut()
            .rev()
            .find(|binding| &*binding.name == name)
        else {
            return Err(Error::new(
                ErrorKind::Internal,
                "a declaration was not declared",
            ));
        };
        binding.initialized = true;
        match binding.target {
            Target::Local(local) => Ok(local),
            Target::TopFunction(_) => Err(Error::new(
                ErrorKind::Internal,
                "a declaration resolved to a function",
            )),
        }
    }

    fn stmt(&mut self, stmt: &mut Stmt) -> Result<(), Error> {
        match stmt {
            Stmt::Expr(expr) => self.expr(expr),
            Stmt::Declare { target, init, .. } => {
                if let Some(init) = init {
                    self.expr(init)?;
                }
                let local = self.initialize(&target.name)?;
                target.var = Some(Var::Local(local));
                Ok(())
            }
            Stmt::FunctionDecl { func, .. } => self.function(*func),
            Stmt::Enter { .. } => Ok(()),
            Stmt::Var(declared) => {
                for (target, init) in declared {
                    if let Some(init) = init {
                        self.expr(init)?;
                    }
                    // A `let` of the same name in an enclosing block would
                    // catch the assignment: JavaScript rejects that.
                    if !self.is_function_var(&target.name) {
                        return Err(self.error(
                            ErrorKind::Syntax,
                            format!("Identifier '{}' has already been declared", target.name),
                            target.offset,
                        ));
                    }
                    let Assignable::Var(var) = self.assignable(&target.name, target.offset)? else {
                        return Err(self.error(
                            ErrorKind::Internal,
                            "a `var` resolved to a constant",
                            target.offset,
                        ));
                    };
                    target.var = Some(var);
                }
                Ok(())
            }
            Stmt::Switch {
                discriminant,
                cases,
                locals,
            } => {
                self.expr(discriminant)?;
                self.frame()?.scopes.push(Scope::default());
                let result = self.switch_cases(cases);
                self.frame()?.scopes.pop();
                *locals = result?;
                Ok(())
            }
            Stmt::Labeled { body, .. } => self.block(body),
            Stmt::Throw(value) => self.expr(value),
            Stmt::Await { temp, value } => {
                self.expr(value)?;
                match self.assignable(&temp.name, temp.offset)? {
                    Assignable::Var(var) => temp.var = Some(var),
                    _ => {
                        return Err(Error::new(ErrorKind::Internal, "an await into a constant"));
                    }
                }
                Ok(())
            }
            Stmt::Try {
                body,
                param,
                handler,
                finalizer,
            } => {
                self.block(body)?;
                if let Some(handler) = handler {
                    // The parameter shares the scope of the block, so that
                    // the block cannot declare it again.
                    self.frame()?.scopes.push(Scope::default());
                    let result = (|| {
                        if let Some(param) = param.as_mut() {
                            let func = self.frame()?.func;
                            let local = self.new_local(func, Arc::clone(&param.name))?;
                            self.scope()?.bindings.push(Binding {
                                name: Arc::clone(&param.name),
                                target: Target::Local(local),
                                constant: false,
                                initialized: true,
                            });
                            param.var = Some(Var::Local(local));
                        }
                        self.statements(handler)
                    })();
                    self.frame()?.scopes.pop();
                    result?;
                }
                if let Some(finalizer) = finalizer {
                    self.block(finalizer)?;
                }
                Ok(())
            }
            Stmt::If {
                condition,
                then,
                otherwise,
            } => {
                self.expr(condition)?;
                self.block(then)?;
                self.block(otherwise)
            }
            Stmt::While {
                condition, body, ..
            } => {
                self.expr(condition)?;
                self.block(body)
            }
            Stmt::For {
                init,
                condition,
                update,
                body,
                per_iteration,
                ..
            } => {
                self.frame()?.scopes.push(Scope::default());
                let result = self.for_parts(init, condition, update, body);
                self.frame()?.scopes.pop();
                let declared = result?;
                if !declared.is_empty() {
                    init.insert(
                        0,
                        Stmt::Enter {
                            locals: declared.clone(),
                            global: false,
                        },
                    );
                }
                *per_iteration = declared;
                Ok(())
            }
            Stmt::Return(value) => match value {
                Some(value) => self.expr(value),
                None => Ok(()),
            },
            Stmt::Break(_) | Stmt::Continue(_) => Ok(()),
            Stmt::Block(body) => self.block(body),
            Stmt::Sequence(stmts) => {
                for stmt in stmts {
                    self.stmt(stmt)?;
                }
                Ok(())
            }
        }
    }

    /// The cases of a switch, in their shared scope; returns the variables
    /// they declare, without the cells of `var` and functions.
    fn switch_cases(
        &mut self,
        cases: &mut [(Option<Expr>, Vec<Stmt>)],
    ) -> Result<Vec<LocalId>, Error> {
        let mut declared = Vec::new();
        let mut hoisted = Vec::new();
        for (_, body) in cases.iter() {
            for stmt in body {
                self.predeclare(stmt, &mut declared, &mut hoisted)?;
            }
        }
        if !hoisted.is_empty() {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "functions declared in a switch are not supported",
            ));
        }
        for (test, body) in cases.iter_mut() {
            if let Some(test) = test {
                self.expr(test)?;
            }
            for stmt in body.iter_mut() {
                self.stmt(stmt)?;
            }
        }
        Ok(declared)
    }

    /// Whether `name`, as seen from here, is the function's `var` (or
    /// parameter) rather than a `let` of an enclosing block.
    fn is_function_var(&self, name: &str) -> bool {
        let Some(frame) = self.stack.last() else {
            return false;
        };
        for (index, scope) in frame.scopes.iter().enumerate().rev() {
            if scope.bindings.iter().any(|binding| &*binding.name == name) {
                // The function scope is the second; the first holds the name
                // of a named function expression.
                return index <= 1;
            }
        }
        false
    }

    /// The parts of a `for` loop, in the loop's scope; returns the variables
    /// its initialiser declares.
    fn for_parts(
        &mut self,
        init: &mut [Stmt],
        condition: &mut Option<Expr>,
        update: &mut Option<Expr>,
        body: &mut Vec<Stmt>,
    ) -> Result<Vec<LocalId>, Error> {
        let mut declared = Vec::new();
        let mut hoisted = Vec::new();
        for stmt in init.iter() {
            self.predeclare(stmt, &mut declared, &mut hoisted)?;
        }
        for stmt in init.iter_mut() {
            self.stmt(stmt)?;
        }
        if let Some(condition) = condition {
            self.expr(condition)?;
        }
        if let Some(update) = update {
            self.expr(update)?;
        }
        self.block(body)?;
        Ok(declared)
    }

    fn expr(&mut self, expr: &mut Expr) -> Result<(), Error> {
        match expr {
            Expr::Literal(_)
            | Expr::Var(_)
            | Expr::FunctionRef(_)
            | Expr::Global(_)
            | Expr::Unbound(_)
            | Expr::Fail(_) => Ok(()),
            Expr::Name(ident) => {
                *expr = match self.lookup(&ident.name, ident.offset)? {
                    (Found::Var(var), _) => Expr::Var(var),
                    (Found::Function(func), _) => Expr::FunctionRef(func),
                    (Found::Global(global), _) => Expr::Global(global),
                    (Found::Unbound, _) if self.open => Expr::Intrinsic {
                        op: Intrinsic::RealmGet(Arc::clone(&ident.name)),
                        args: Vec::new(),
                    },
                    (Found::Unbound, _) => Expr::Unbound(Arc::clone(&ident.name)),
                    (Found::Uninitialized, _) => uninitialized(&ident.name),
                };
                Ok(())
            }
            // `typeof x` of an undeclared `x` is `"undefined"`, not an error.
            Expr::Unary {
                op: UnaryOp::Typeof,
                operand,
            } if matches!(&**operand, Expr::Name(_)) => {
                self.expr(operand)?;
                let replacement = match &**operand {
                    Expr::Unbound(_) => {
                        Some(Expr::Literal(crate::value::Value::string("undefined")))
                    }
                    Expr::Intrinsic {
                        op: Intrinsic::RealmGet(name),
                        ..
                    } => Some(Expr::Intrinsic {
                        op: Intrinsic::RealmTypeof(Arc::clone(name)),
                        args: Vec::new(),
                    }),
                    _ => None,
                };
                if let Some(replacement) = replacement {
                    *expr = replacement;
                }
                Ok(())
            }
            Expr::Sequence(exprs) => {
                for expr in exprs {
                    self.expr(expr)?;
                }
                Ok(())
            }
            Expr::OptionalChain(inner) | Expr::Optional(inner) => self.expr(inner),
            Expr::Delete { object, key, .. } => {
                self.expr(object)?;
                self.key(key)
            }
            Expr::New { callee, args, .. } => {
                self.expr(callee)?;
                for arg in args {
                    self.expr(arg)?;
                }
                Ok(())
            }
            Expr::Class(class) => self.class(class),
            Expr::SuperCall {
                args,
                spread,
                this,
                new_target,
                fields,
            } => {
                let (func, through_arrow) = self.enclosing_method();
                if self.function_mut(func)?.kind != FunctionKind::DerivedConstructor {
                    return Err(self.error(
                        ErrorKind::Syntax,
                        "'super' keyword unexpected here",
                        new_target.offset,
                    ));
                }
                if through_arrow {
                    return Err(self.error(
                        ErrorKind::Unsupported,
                        "`super()` in an arrow function is not supported yet",
                        new_target.offset,
                    ));
                }
                for arg in args {
                    self.expr(arg)?;
                }
                if let Some(spread) = spread {
                    self.expr(spread)?;
                }
                self.expr(this)?;
                self.expr(fields)?;
                match self.lookup(&new_target.name, new_target.offset)? {
                    (Found::Var(var), _) => new_target.var = Some(var),
                    _ => return Err(Error::new(ErrorKind::Internal, "no slot for new.target")),
                }
                Ok(())
            }
            Expr::SuperMember {
                key,
                call,
                this,
                class,
                is_static,
            } => {
                let offset = match &**this {
                    Expr::This { offset, .. } => *offset,
                    _ => 0,
                };
                let (func, _) = self.enclosing_method();
                let function = self.function_mut(func)?;
                match function.home {
                    Some(home) => *is_static = home == Home::Static,
                    None if function.kind == FunctionKind::Method => {
                        return Err(self.error(
                            ErrorKind::Unsupported,
                            "`super` in a method of an object literal is not supported yet",
                            offset,
                        ));
                    }
                    None => {
                        return Err(self.error(
                            ErrorKind::Syntax,
                            "'super' keyword unexpected here",
                            offset,
                        ));
                    }
                }
                self.key(key)?;
                if let Some((args, _)) = call {
                    for arg in args {
                        self.expr(arg)?;
                    }
                }
                self.expr(this)?;
                self.expr(class)
            }
            Expr::Intrinsic { args, .. } => {
                for arg in args {
                    self.expr(arg)?;
                }
                Ok(())
            }
            Expr::Await(_) => Err(Error::new(ErrorKind::Internal, "an await was not lifted")),
            Expr::Spread(_) => Err(Error::new(
                ErrorKind::Internal,
                "a spread was not rewritten",
            )),
            Expr::InitFields { fields, this } => {
                self.expr(fields)?;
                self.expr(this)
            }
            Expr::DefineField { value, this, .. } => {
                self.expr(value)?;
                self.expr(this)
            }
            Expr::Function(func) => self.function(*func),
            // In a realm, `this` at the top level is the global object.
            Expr::This { .. } if self.open && self.this_is_global() => {
                *expr = Expr::Intrinsic {
                    op: Intrinsic::GlobalThis,
                    args: Vec::new(),
                };
                Ok(())
            }
            Expr::This {
                offset,
                var,
                strict,
            } => {
                let (found, owner_strict) = self.this(*offset)?;
                *var = Some(found);
                *strict = owner_strict;
                Ok(())
            }
            Expr::Assign { target, value, op } => {
                self.expr(value)?;
                // A constant is assigned after its new value is computed,
                // and a variable before its declaration after it is read.
                let fail = match self.assignable(&target.name, target.offset)? {
                    Assignable::Var(var) => {
                        target.var = Some(var);
                        return Ok(());
                    }
                    Assignable::Constant => constant_assignment(),
                    Assignable::Uninitialized if op.is_some() => {
                        *expr = uninitialized(&target.name);
                        return Ok(());
                    }
                    Assignable::Uninitialized => uninitialized(&target.name),
                    Assignable::Realm => {
                        // `x op= v` reads `x` before it computes `v`.
                        let name = Arc::clone(&target.name);
                        let value = std::mem::replace(
                            &mut **value,
                            Expr::Literal(crate::value::Value::Undefined),
                        );
                        let value = match op {
                            Some(op) => Expr::Binary {
                                op: crate::ast::BinaryOp::Arith(*op),
                                left: Box::new(Expr::Intrinsic {
                                    op: Intrinsic::RealmGet(Arc::clone(&name)),
                                    args: Vec::new(),
                                }),
                                right: Box::new(value),
                            },
                            None => value,
                        };
                        let strict = self.strict()?;
                        *expr = Expr::Intrinsic {
                            op: Intrinsic::RealmSet { name, strict },
                            args: vec![value],
                        };
                        return Ok(());
                    }
                };
                let value =
                    std::mem::replace(&mut **value, Expr::Literal(crate::value::Value::Undefined));
                *expr = Expr::Sequence(vec![value, fail]);
                Ok(())
            }
            Expr::Update {
                target,
                increment,
                prefix,
            } => {
                match self.assignable(&target.name, target.offset)? {
                    Assignable::Var(var) => target.var = Some(var),
                    Assignable::Constant => *expr = constant_assignment(),
                    Assignable::Uninitialized => *expr = uninitialized(&target.name),
                    Assignable::Realm => {
                        *expr = Expr::Intrinsic {
                            op: Intrinsic::RealmUpdate {
                                name: Arc::clone(&target.name),
                                increment: *increment,
                                prefix: *prefix,
                            },
                            args: Vec::new(),
                        };
                    }
                }
                Ok(())
            }
            Expr::Unary { operand, .. } => self.expr(operand),
            Expr::Binary { left, right, .. } | Expr::Logical { left, right, .. } => {
                self.expr(left)?;
                self.expr(right)
            }
            Expr::Conditional {
                condition,
                then,
                otherwise,
            } => {
                self.expr(condition)?;
                self.expr(then)?;
                self.expr(otherwise)
            }
            Expr::Call { args, .. } => {
                for arg in args {
                    self.expr(arg)?;
                }
                Ok(())
            }
            Expr::CallValue { callee, args, .. } => {
                self.expr(callee)?;
                for arg in args.iter_mut() {
                    self.expr(arg)?;
                }
                // A function declared at the top level is called directly,
                // and specialised for its argument types.
                if let Expr::FunctionRef(func) = **callee
                    && !self.function_mut(func)?.rest
                    && !self.function_mut(func)?.uses_arguments
                {
                    *expr = Expr::Call {
                        callee: func,
                        args: std::mem::take(args),
                    };
                }
                Ok(())
            }
            Expr::CallMethod {
                object, key, args, ..
            } => {
                self.expr(object)?;
                self.key(key)?;
                for arg in args {
                    self.expr(arg)?;
                }
                Ok(())
            }
            Expr::Object(properties) => {
                for property in properties {
                    if property.kind == crate::ast::PropKind::CoverInit {
                        return Err(Error::new(
                            ErrorKind::Syntax,
                            "Invalid shorthand property initializer",
                        ));
                    }
                    self.key(&mut property.key)?;
                    self.expr(&mut property.value)?;
                }
                Ok(())
            }
            Expr::Array(elements) => {
                for element in elements {
                    self.expr(element)?;
                }
                Ok(())
            }
            Expr::Member { object, key } => {
                self.expr(object)?;
                self.key(key)
            }
            Expr::UpdateMember { object, key, .. } => {
                self.note_arguments_write(object)?;
                self.expr(object)?;
                self.key(key)
            }
            Expr::AssignMember {
                object, key, value, ..
            } => {
                self.note_arguments_write(object)?;
                self.expr(object)?;
                self.key(key)?;
                self.expr(value)
            }
        }
    }

    fn key(&mut self, key: &mut Key) -> Result<(), Error> {
        match key {
            Key::Static(_) => Ok(()),
            Key::Computed(expr) => self.expr(expr),
        }
    }

    /// Resolves the target of an assignment or of `++` and `--`.
    fn assignable(&mut self, name: &str, offset: usize) -> Result<Assignable, Error> {
        self.assigning = true;
        let found = self.lookup(name, offset);
        self.assigning = false;
        match found? {
            (Found::Var(var), false) => Ok(Assignable::Var(var)),
            (Found::Var(_), true) => Ok(Assignable::Constant),
            (Found::Uninitialized, _) => Ok(Assignable::Uninitialized),
            (Found::Function(_), _) => Err(self.error(
                ErrorKind::Unsupported,
                format!("cannot assign to function `{name}`"),
                offset,
            )),
            (Found::Global(_), _) => Err(self.error(
                ErrorKind::Unsupported,
                format!("assigning the global `{name}` is not supported yet"),
                offset,
            )),
            (Found::Unbound, _) if self.open => Ok(Assignable::Realm),
            (Found::Unbound, _) => Err(self.error(
                ErrorKind::Unsupported,
                format!("`{name}` is not declared; assigning it would create a global, which is not supported"),
                offset,
            )),
        }
    }

    /// Finds what `name` refers to from the innermost function, capturing it
    /// when it belongs to an enclosing one. Also returns whether it is a
    /// constant.
    fn lookup(&mut self, name: &str, offset: usize) -> Result<(Found, bool), Error> {
        let innermost = self.stack.len() - 1;
        for depth in (0..=innermost).rev() {
            let frame = &self.stack[depth];
            let found = frame.scopes.iter().rev().find_map(|scope| {
                scope
                    .bindings
                    .iter()
                    .rev()
                    .find(|binding| &*binding.name == name)
                    .map(|binding| {
                        (
                            binding.target,
                            binding.constant,
                            binding.initialized,
                            scope.outermost,
                        )
                    })
            });
            let Some((target, constant, initialized, outermost)) = found else {
                continue;
            };
            let owner = frame.func;
            if self.assigning
                && let Target::Local(local) = target
                && local < self.functions[owner].params
                && !self.assigned_params.contains(&owner)
            {
                self.assigned_params.push(owner);
            }
            let local = match target {
                Target::TopFunction(func) => return Ok((Found::Function(func), true)),
                Target::Local(local) => local,
            };
            if depth == innermost {
                if !initialized {
                    return Ok((Found::Uninitialized, constant));
                }
                return Ok((Found::Var(Var::Local(local)), constant));
            }
            self.function_mut(owner)?.captured[local] = true;
            if owner == SCRIPT && outermost && !self.open {
                return Ok((Found::Var(Var::Global(local)), constant));
            }
            let var = self.thread_capture(depth, local, name)?;
            return Ok((Found::Var(var), constant));
        }
        if name == "arguments"
            && let Some(found) = self.arguments(offset)?
        {
            return Ok(found);
        }
        if let Some(global) = Global::from_name(name)
            && (self.open || !global.realm_only())
        {
            return Ok((Found::Global(global), false));
        }
        // In a realm, the global object may have it, or a script add it:
        // looked up when it runs, and refused then if it is still missing.
        if UNSUPPORTED_GLOBALS.contains(&name) && !self.open {
            return Err(self.error(
                ErrorKind::Unsupported,
                format!("the global `{name}` is not supported yet"),
                offset,
            ));
        }
        Ok((Found::Unbound, false))
    }

    /// Makes slot `local` of the function at `owner_depth` reachable from the
    /// innermost function, through a capture of every function in between.
    fn thread_capture(
        &mut self,
        owner_depth: usize,
        local: LocalId,
        name: &str,
    ) -> Result<Var, Error> {
        let mut from = Var::Local(local);
        for depth in owner_depth + 1..self.stack.len() {
            let func = self.stack[depth].func;
            let captures = &mut self.function_mut(func)?.captures;
            let index = match captures.iter().position(|capture| capture.from == from) {
                Some(index) => index,
                None => {
                    captures.push(Capture {
                        from,
                        name: Arc::from(name),
                    });
                    captures.len() - 1
                }
            };
            from = Var::Capture(index);
        }
        Ok(from)
    }

    /// Resolves `this`: the `this` of the nearest function that is not an
    /// arrow function. Also returns whether that function is strict.
    /// The innermost function that is not an arrow function, and whether
    /// arrow functions lie in between.
    fn enclosing_method(&self) -> (FuncId, bool) {
        let innermost = self.stack.len() - 1;
        let mut depth = innermost;
        while depth > 0 && self.stack[depth].arrow {
            depth -= 1;
        }
        (self.stack[depth].func, depth != innermost)
    }

    /// A class: its name, the class itself and its fields function are
    /// bound in a scope of its own, where `extends` and every member are
    /// resolved.
    fn class(&mut self, class: &mut Class) -> Result<(), Error> {
        self.frame()?.scopes.push(Scope::default());
        let result = self.class_body(class);
        self.frame()?.scopes.pop();
        result
    }

    fn class_body(&mut self, class: &mut Class) -> Result<(), Error> {
        let func = self.frame()?.func;
        let mut locals = Vec::new();
        let hidden = [&mut class.class_binding, &mut class.fields_binding];
        for ident in class.name.iter_mut().chain(hidden) {
            let local = self.new_local(func, Arc::clone(&ident.name))?;
            self.scope()?.bindings.push(Binding {
                name: Arc::clone(&ident.name),
                target: Target::Local(local),
                constant: true,
                initialized: false,
            });
            ident.var = Some(Var::Local(local));
            locals.push(local);
        }
        class.locals = locals;
        if let Some(extends) = class.extends.as_mut() {
            self.expr(extends)?;
        }
        self.function(class.constructor)?;
        for member in &class.members {
            self.function(member.func)?;
        }
        for func in [class.fields, class.static_fields].into_iter().flatten() {
            self.function(func)?;
        }
        Ok(())
    }

    /// `arguments` that nothing declares: the object of the nearest
    /// function that is not an arrow, made by its call. A sloppy function
    /// whose parameters are plain names maps them to its `arguments`:
    /// assigning one changes the other, which the engine does not do, so
    /// such a function may not assign its parameters or `arguments`.
    fn arguments(&mut self, offset: usize) -> Result<Option<(Found, bool)>, Error> {
        let mut depth = self.stack.len() - 1;
        while depth > 0 && self.stack[depth].arrow {
            depth -= 1;
        }
        let func = self.stack[depth].func;
        if func == SCRIPT {
            return Ok(None);
        }
        let function = self.function_mut(func)?;
        if function.kind.is_class()
            || function.home.is_some() && function.kind == FunctionKind::Arrow
        {
            return Ok(None);
        }
        let mapped = !function.strict
            && !function.rest
            && function.length.is_none()
            && function.params > 0
            && function
                .param_names
                .iter()
                .all(|(name, _)| !name.starts_with('%'));
        if function.arguments_local.is_none() {
            let local = self.new_local(func, Arc::from("arguments"))?;
            self.function_mut(func)?.arguments_local = Some(local);
            let scopes = &mut self.stack[depth].scopes;
            let scope = scopes.get_mut(1).or(None);
            let binding = Binding {
                name: Arc::from("arguments"),
                target: Target::Local(local),
                constant: false,
                initialized: true,
            };
            match scope {
                Some(scope) => scope.bindings.push(binding),
                None => scopes[0].bindings.push(binding),
            }
        }
        if mapped {
            self.mapped.push((func, offset));
        }
        let found = self.lookup("arguments", offset)?;
        Ok(Some(found))
    }

    /// Notes a write into `arguments`, before its name is resolved: it
    /// belongs to the nearest function that is not an arrow.
    fn note_arguments_write(&mut self, object: &Expr) -> Result<(), Error> {
        if let Expr::Name(ident) = object
            && &*ident.name == "arguments"
        {
            let mut depth = self.stack.len() - 1;
            while depth > 0 && self.stack[depth].arrow {
                depth -= 1;
            }
            let func = self.stack[depth].func;
            if !self.assigned_params.contains(&func) {
                self.assigned_params.push(func);
            }
        }
        Ok(())
    }

    /// Refuses mapped `arguments` whose mapping would show: a function that
    /// assigns a parameter, or writes into its `arguments`.
    fn check_mapped(&self) -> Result<(), Error> {
        for &(func, offset) in &self.mapped {
            if self.assigned_params.contains(&func) {
                return Err(self.error(
                    ErrorKind::Unsupported,
                    "`arguments` of a sloppy function that assigns its parameters, or writes into `arguments`, is not supported yet",
                    offset,
                ));
            }
        }
        Ok(())
    }

    /// Whether `this` here is the script's: outside any function but arrows.
    fn this_is_global(&self) -> bool {
        let mut depth = self.stack.len() - 1;
        while depth > 0 && self.stack[depth].arrow {
            depth -= 1;
        }
        self.stack[depth].func == SCRIPT
    }

    fn this(&mut self, offset: usize) -> Result<(Var, bool), Error> {
        let innermost = self.stack.len() - 1;
        let mut depth = innermost;
        while depth > 0 && self.stack[depth].arrow {
            depth -= 1;
        }
        let func = self.stack[depth].func;
        if func == SCRIPT {
            return Err(self.error(
                ErrorKind::Unsupported,
                "`this` outside a function is the global object, which is not supported yet",
                offset,
            ));
        }
        let function = self.function_mut(func)?;
        let strict = function.strict;
        let local = match function.this_local {
            Some(local) => local,
            None => {
                let local = self.new_local(func, Arc::from("this"))?;
                self.function_mut(func)?.this_local = Some(local);
                local
            }
        };
        if depth == innermost {
            return Ok((Var::Local(local), strict));
        }
        self.function_mut(func)?.captured[local] = true;
        Ok((self.thread_capture(depth, local, "this")?, strict))
    }
}
