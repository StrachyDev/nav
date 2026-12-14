// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Type inference by call signature.
//!
//! Every function is analysed once per combination of argument types it is
//! called with: that combination is a specialisation. Analysing the top-level
//! script discovers the first calls; analysing each specialisation discovers
//! more. Types only grow, and there are finitely many, so a worklist reaches a
//! fixed point:
//!
//! - inside a specialisation, the body is typed again until the types of its
//!   variables stop changing, which covers a variable whose type changes in a
//!   loop;
//! - when the return type of a specialisation grows, the specialisations that
//!   call it are typed again.
//!
//! Variables are typed flow-insensitively: a variable has one type, the union
//! of everything assigned to it.
//!
//! A function called through a value (a closure, a function passed as an
//! argument) is not known at the call: it runs its generic specialisation,
//! whose parameters accept any type, and the call may return any type. A
//! variable captured by a closure may change behind the back of the code
//! being typed, so it has any type too.

use std::collections::{HashMap, VecDeque};

use crate::ast::{
    Expr, FuncId, FunctionKind, Intrinsic, Key, SCRIPT, Script, Stmt, Var, completes,
};
use crate::types::{self, TypeSet};

pub(crate) type SpecId = usize;

/// Most specialisations kept per function. Further argument combinations
/// share one generic version whose parameters accept any type.
const MAX_SPECIALIZATIONS: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct SpecKey {
    pub(crate) func: FuncId,
    pub(crate) params: Box<[TypeSet]>,
}

#[derive(Debug)]
pub(crate) struct SpecInfo {
    pub(crate) key: SpecKey,
    pub(crate) locals: Vec<TypeSet>,
    pub(crate) ret: TypeSet,
    callers: Vec<SpecId>,
}

#[derive(Debug)]
pub(crate) struct Analysis {
    /// Specialisations in creation order; the script is the first.
    pub(crate) specs: Vec<SpecInfo>,
    /// The specialisation used for each call signature met, including the
    /// signatures sent to a generic version.
    routes: HashMap<SpecKey, SpecId>,
    counts: Vec<usize>,
    queue: VecDeque<SpecId>,
    queued: Vec<bool>,
}

/// Whether a property access reads `length` by name.
pub(crate) fn is_length(key: &Key) -> bool {
    matches!(key, Key::Static(name) if &**name == "length")
}

/// The signature of a call: missing arguments are `undefined` and extra
/// arguments are not part of it.
pub(crate) fn call_key(script: &Script, callee: FuncId, args: &[TypeSet]) -> SpecKey {
    let params = (0..script.functions[callee].params)
        .map(|index| args.get(index).copied().unwrap_or(TypeSet::UNDEFINED))
        .collect();
    SpecKey {
        func: callee,
        params,
    }
}

/// The signature of the generic specialisation of `func`, which calls
/// through a value use.
pub(crate) fn generic_key(script: &Script, func: FuncId) -> SpecKey {
    SpecKey {
        func,
        params: vec![TypeSet::ANY; script.functions[func].params].into(),
    }
}

/// The type of every slot at the start of a specialisation: the
/// parameters' from the signature, `any` for captured slots and `this`, a
/// function for the slot of a function's own name.
fn initial_locals(script: &Script, key: &SpecKey) -> Vec<TypeSet> {
    let function = &script.functions[key.func];
    let mut locals = vec![TypeSet::EMPTY; function.locals.len()];
    locals[..key.params.len()].copy_from_slice(&key.params);
    for (local, captured) in function.captured.iter().enumerate() {
        if *captured {
            locals[local] = TypeSet::ANY;
        }
    }
    if let Some(local) = function.this_local {
        locals[local] = TypeSet::ANY;
    }
    if let Some(local) = function.arguments_local {
        locals[local] = TypeSet::OBJECT;
    }
    if let Some(local) = function.self_local
        && !function.captured[local]
    {
        locals[local] = TypeSet::FUNCTION;
    }
    if let Some(local) = function.new_target_local
        && !function.captured[local]
    {
        locals[local] = TypeSet::FUNCTION;
    }
    locals
}

/// The type of what an intrinsic gives.
pub(crate) fn intrinsic_result(op: &Intrinsic) -> TypeSet {
    match op {
        Intrinsic::Iterate { .. }
        | Intrinsic::ObjectRest
        | Intrinsic::ArrayRest(_)
        | Intrinsic::ForInKeys
        | Intrinsic::Spread(_) => TypeSet::OBJECT,
        Intrinsic::ForInHas | Intrinsic::IterNext => TypeSet::BOOLEAN,
        Intrinsic::PropertyKey => TypeSet::STRING.union(TypeSet::SYMBOL),
        Intrinsic::NameFunction(_) => TypeSet::FUNCTION,
        Intrinsic::Iterator { .. } | Intrinsic::RegExp { .. } => TypeSet::OBJECT,
        Intrinsic::RealmGet(_) | Intrinsic::RealmSet { .. } => TypeSet::ANY,
        Intrinsic::RealmTypeof(_) => TypeSet::STRING,
        Intrinsic::GlobalThis => TypeSet::OBJECT,
        Intrinsic::RealmUpdate { .. } => TypeSet::NUMBER,
        Intrinsic::IterValue | Intrinsic::IterAt(_) => TypeSet::ANY,
        Intrinsic::RequireObject { .. } => TypeSet::ANY,
        Intrinsic::Apply(_) => TypeSet::ANY,
        Intrinsic::Construct(_) => TypeSet::OBJECT.union(TypeSet::FUNCTION),
    }
}

pub(crate) fn analyze(script: &Script) -> Analysis {
    let mut analysis = Analysis {
        specs: Vec::new(),
        routes: HashMap::new(),
        counts: vec![0; script.functions.len()],
        queue: VecDeque::new(),
        queued: Vec::new(),
    };
    analysis.route(
        script,
        SpecKey {
            func: SCRIPT,
            params: Box::new([]),
        },
    );
    while let Some(id) = analysis.queue.pop_front() {
        analysis.queued[id] = false;
        analysis.analyze_spec(script, id);
    }
    analysis
}

impl Analysis {
    /// Returns the specialisation that calls with `key` use.
    pub(crate) fn route_of(&self, key: &SpecKey) -> Option<SpecId> {
        self.routes.get(key).copied()
    }

    fn route(&mut self, script: &Script, key: SpecKey) -> SpecId {
        if let Some(&id) = self.routes.get(&key) {
            return id;
        }
        let generic = key.params.iter().all(|param| *param == TypeSet::ANY);
        if self.counts[key.func] >= MAX_SPECIALIZATIONS && !generic {
            let generic_key = SpecKey {
                func: key.func,
                params: vec![TypeSet::ANY; key.params.len()].into(),
            };
            let id = self.route(script, generic_key);
            self.routes.insert(key, id);
            return id;
        }

        self.counts[key.func] += 1;
        let locals = initial_locals(script, &key);
        let id = self.specs.len();
        self.specs.push(SpecInfo {
            key: key.clone(),
            locals,
            ret: TypeSet::EMPTY,
            callers: Vec::new(),
        });
        self.queued.push(false);
        self.routes.insert(key, id);
        self.enqueue(id);
        id
    }

    fn enqueue(&mut self, id: SpecId) {
        if !self.queued[id] {
            self.queued[id] = true;
            self.queue.push_back(id);
        }
    }

    fn analyze_spec(&mut self, script: &Script, id: SpecId) {
        let function = &script.functions[self.specs[id].key.func];
        let mut locals = self.specs[id].locals.clone();
        let mut ret = self.specs[id].ret;
        loop {
            let before = locals.clone();
            let mut typer = Typer {
                analysis: self,
                script,
                caller: id,
                locals: &mut locals,
                ret: &mut ret,
            };
            typer.block(&function.body);
            if locals == before {
                break;
            }
        }
        if completes(&function.body) {
            ret = ret.union(TypeSet::UNDEFINED);
        }
        // An async function returns its promise.
        if function.is_async {
            ret = TypeSet::OBJECT;
        }
        // A derived constructor returns the object `super()` gave `this`.
        if function.kind == FunctionKind::DerivedConstructor {
            ret = ret.union(TypeSet::OBJECT.union(TypeSet::FUNCTION));
        }
        self.specs[id].locals = locals;
        if ret != self.specs[id].ret {
            self.specs[id].ret = ret;
            for caller in self.specs[id].callers.clone() {
                self.enqueue(caller);
            }
        }
    }
}

/// Types one pass over a specialisation's body. The rules themselves live in
/// [`crate::types`], shared with lowering so both agree.
struct Typer<'a> {
    analysis: &'a mut Analysis,
    script: &'a Script,
    caller: SpecId,
    locals: &'a mut [TypeSet],
    ret: &'a mut TypeSet,
}

impl Typer<'_> {
    fn block(&mut self, stmts: &[Stmt]) {
        for stmt in stmts {
            self.stmt(stmt);
        }
    }

    fn stmt(&mut self, stmt: &Stmt) {
        match stmt {
            Stmt::Expr(expr) => {
                self.expr(expr);
            }
            Stmt::Declare { target, init, .. } => {
                let ty = match init {
                    Some(init) => self.expr(init),
                    None => TypeSet::UNDEFINED,
                };
                if let Some(var) = target.var {
                    self.assign(var, ty);
                }
            }
            Stmt::FunctionDecl { .. } | Stmt::Enter { .. } => {}
            Stmt::Var(declared) => {
                for (target, init) in declared {
                    if let Some(init) = init {
                        let ty = self.expr(init);
                        if let Some(var) = target.var {
                            self.assign(var, ty);
                        }
                    }
                }
            }
            Stmt::Switch {
                discriminant,
                cases,
                ..
            } => {
                self.expr(discriminant);
                for (test, body) in cases {
                    if let Some(test) = test {
                        self.expr(test);
                    }
                    self.block(body);
                }
            }
            Stmt::Labeled { body, .. } => self.block(body),
            Stmt::Throw(value) => {
                self.expr(value);
            }
            Stmt::Await { temp, value } => {
                self.expr(value);
                if let Some(var) = temp.var {
                    self.assign(var, TypeSet::ANY);
                }
            }
            Stmt::Try {
                body,
                param,
                handler,
                finalizer,
            } => {
                self.block(body);
                if let Some(Var::Local(local)) = param.as_ref().and_then(|param| param.var) {
                    self.assign(Var::Local(local), TypeSet::ANY);
                }
                if let Some(handler) = handler {
                    self.block(handler);
                }
                if let Some(finalizer) = finalizer {
                    self.block(finalizer);
                }
            }
            Stmt::If {
                condition,
                then,
                otherwise,
            } => {
                self.expr(condition);
                self.block(then);
                self.block(otherwise);
            }
            Stmt::While {
                condition, body, ..
            } => {
                self.expr(condition);
                self.block(body);
            }
            Stmt::For {
                init,
                condition,
                update,
                body,
                ..
            } => {
                self.block(init);
                if let Some(condition) = condition {
                    self.expr(condition);
                }
                if let Some(update) = update {
                    self.expr(update);
                }
                self.block(body);
            }
            Stmt::Return(value) => {
                let ty = match value {
                    Some(value) => self.expr(value),
                    None => TypeSet::UNDEFINED,
                };
                *self.ret = self.ret.union(ty);
            }
            Stmt::Break(_) | Stmt::Continue(_) => {}
            Stmt::Block(body) | Stmt::Sequence(body) => self.block(body),
        }
    }

    fn captured(&self, local: usize) -> bool {
        let func = self.analysis.specs[self.caller].key.func;
        self.script.functions[func].captured[local]
    }

    /// Records that `var` may hold a value of type `ty`. A captured variable
    /// already has any type.
    fn assign(&mut self, var: Var, ty: TypeSet) {
        if let Var::Local(local) = var
            && !self.captured(local)
        {
            self.locals[local] = self.locals[local].union(ty);
        }
    }

    fn read(&self, var: Var) -> TypeSet {
        match var {
            Var::Local(local) if !self.captured(local) => self.locals[local],
            _ => TypeSet::ANY,
        }
    }

    /// A function created as a value: its generic specialisation must exist.
    fn function_value(&mut self, func: FuncId) -> TypeSet {
        let key = generic_key(self.script, func);
        self.analysis.route(self.script, key);
        TypeSet::FUNCTION
    }

    fn expr(&mut self, expr: &Expr) -> TypeSet {
        match expr {
            Expr::Literal(value) => TypeSet::of(value.kind()),
            // Resolution replaced every name.
            Expr::Name(_) => TypeSet::ANY,
            Expr::Var(var) => self.read(*var),
            Expr::FunctionRef(func) | Expr::Function(func) => self.function_value(*func),
            Expr::This { .. } => TypeSet::ANY,
            Expr::Unbound(_) | Expr::Fail(_) => TypeSet::EMPTY,
            Expr::Sequence(exprs) => {
                let mut ty = TypeSet::UNDEFINED;
                let mut reached = true;
                for expr in exprs {
                    ty = self.expr(expr);
                    reached &= !ty.is_empty();
                }
                if reached { ty } else { TypeSet::EMPTY }
            }
            Expr::OptionalChain(inner) => {
                let ty = self.expr(inner);
                ty.union(TypeSet::UNDEFINED)
            }
            Expr::Optional(inner) => {
                let ty = self.expr(inner);
                ty.without(crate::types::Kind::Undefined)
                    .without(crate::types::Kind::Null)
            }
            Expr::Delete { object, key, .. } => {
                let object = self.expr(object);
                let key = self.key(key);
                types::boolean_result(&[object, key])
            }
            Expr::New { callee, args, .. } => {
                let callee = self.expr(callee);
                let args: Vec<TypeSet> = args.iter().map(|arg| self.expr(arg)).collect();
                types::reachable(
                    &[types::call_result(callee, &args)],
                    TypeSet::OBJECT.union(TypeSet::FUNCTION),
                )
            }
            Expr::Class(class) => {
                let extends = class
                    .extends
                    .as_ref()
                    .map_or(TypeSet::FUNCTION, |extends| self.expr(extends));
                let members = class.members.iter().map(|member| member.func);
                let fields = [class.fields, class.static_fields].into_iter().flatten();
                for func in members.chain(fields).chain([class.constructor]) {
                    self.function_value(func);
                }
                for var in class
                    .name
                    .iter()
                    .chain([&class.class_binding])
                    .filter_map(|ident| ident.var)
                {
                    self.assign(var, TypeSet::FUNCTION);
                }
                if let Some(var) = class.fields_binding.var {
                    self.assign(var, TypeSet::FUNCTION.union(TypeSet::UNDEFINED));
                }
                types::reachable(&[extends], TypeSet::FUNCTION)
            }
            Expr::SuperCall {
                args,
                spread,
                fields,
                ..
            } => {
                let mut operands: Vec<TypeSet> = args.iter().map(|arg| self.expr(arg)).collect();
                if let Some(spread) = spread {
                    operands.push(self.expr(spread));
                }
                operands.push(self.expr(fields));
                types::reachable(&operands, TypeSet::OBJECT.union(TypeSet::FUNCTION))
            }
            Expr::SuperMember {
                key, call, class, ..
            } => {
                let mut operands = vec![self.expr(class), self.key(key)];
                if let Some((args, _)) = call {
                    operands.extend(args.iter().map(|arg| self.expr(arg)));
                }
                types::reachable(&operands, TypeSet::ANY)
            }
            Expr::Intrinsic { op, args } => {
                let args: Vec<TypeSet> = args.iter().map(|arg| self.expr(arg)).collect();
                types::reachable(&args, intrinsic_result(op))
            }
            Expr::Spread(_) | Expr::Await(_) => TypeSet::ANY,
            Expr::InitFields { fields, .. } => {
                let fields = self.expr(fields);
                types::reachable(&[fields], TypeSet::UNDEFINED)
            }
            Expr::DefineField { value, .. } => {
                let value = self.expr(value);
                types::reachable(&[value], TypeSet::UNDEFINED)
            }
            Expr::Global(global) => {
                if global.is_namespace() {
                    TypeSet::OBJECT
                } else {
                    TypeSet::FUNCTION
                }
            }
            Expr::Assign { target, op, value } => {
                let value = self.expr(value);
                let Some(var) = target.var else {
                    return TypeSet::ANY;
                };
                let ty = match op {
                    None => value,
                    Some(op) => types::arith_result(*op, self.read(var), value),
                };
                self.assign(var, ty);
                ty
            }
            Expr::Update { target, .. } => {
                let Some(var) = target.var else {
                    return TypeSet::NUMBER;
                };
                let ty = types::number_result(&[self.read(var)]);
                self.assign(var, ty);
                ty
            }
            Expr::Unary { op, operand } => {
                let operand = self.expr(operand);
                types::unary_result(*op, operand)
            }
            Expr::Binary { op, left, right } => {
                let left = self.expr(left);
                let right = self.expr(right);
                types::binary_result(*op, left, right)
            }
            Expr::Logical { op, left, right } => {
                let left = self.expr(left);
                let right = self.expr(right);
                types::logical_result(*op, left, right)
            }
            Expr::Conditional {
                condition,
                then,
                otherwise,
            } => {
                let condition = self.expr(condition);
                let then = self.expr(then);
                let otherwise = self.expr(otherwise);
                if condition.is_empty() {
                    TypeSet::EMPTY
                } else {
                    then.union(otherwise)
                }
            }
            Expr::Call { callee, args } => self.call(*callee, args),
            Expr::CallValue { callee, args, .. } => {
                let callee = self.expr(callee);
                let args: Vec<TypeSet> = args.iter().map(|arg| self.expr(arg)).collect();
                types::call_result(callee, &args)
            }
            Expr::CallMethod {
                object, key, args, ..
            } => {
                let object = self.expr(object);
                let key = self.key(key);
                let args: Vec<TypeSet> = args.iter().map(|arg| self.expr(arg)).collect();
                types::call_result(types::reachable(&[object, key], TypeSet::ANY), &args)
            }
            Expr::Object(properties) => {
                let types: Vec<TypeSet> = properties
                    .iter()
                    .flat_map(|property| [self.key(&property.key), self.expr(&property.value)])
                    .collect();
                if types.iter().any(|ty| ty.is_empty()) {
                    TypeSet::EMPTY
                } else {
                    TypeSet::OBJECT
                }
            }
            Expr::Array(elements) => {
                let types: Vec<TypeSet> =
                    elements.iter().map(|element| self.expr(element)).collect();
                if types.iter().any(|ty| ty.is_empty()) {
                    TypeSet::EMPTY
                } else {
                    TypeSet::OBJECT
                }
            }
            Expr::Member { object, key } => {
                let object = self.expr(object);
                let key_ty = self.key(key);
                if key_ty.is_empty() {
                    TypeSet::EMPTY
                } else {
                    types::member_result(object, is_length(key))
                }
            }
            Expr::AssignMember {
                object,
                key,
                op,
                value,
                ..
            } => {
                let object = self.expr(object);
                let key_ty = self.key(key);
                let value = self.expr(value);
                if object.is_empty() || key_ty.is_empty() {
                    return TypeSet::EMPTY;
                }
                match op {
                    None => value,
                    Some(op) => types::arith_result(*op, TypeSet::ANY, value),
                }
            }
            Expr::UpdateMember { object, key, .. } => {
                let object = self.expr(object);
                let key_ty = self.key(key);
                types::number_result(&[object, key_ty])
            }
        }
    }

    /// Types a computed key; a static key always has a value.
    fn key(&mut self, key: &Key) -> TypeSet {
        match key {
            Key::Static(_) => TypeSet::STRING,
            Key::Computed(expr) => self.expr(expr),
        }
    }

    fn call(&mut self, callee: FuncId, args: &[Expr]) -> TypeSet {
        let types: Vec<TypeSet> = args.iter().map(|arg| self.expr(arg)).collect();
        // An argument that never produces a value means the call is never
        // reached.
        if types.iter().any(|ty| ty.is_empty()) {
            return TypeSet::EMPTY;
        }
        let key = call_key(self.script, callee, &types);
        let id = self.analysis.route(self.script, key);
        let callers = &mut self.analysis.specs[id].callers;
        if !callers.contains(&self.caller) {
            callers.push(self.caller);
        }
        self.analysis.specs[id].ret
    }
}
