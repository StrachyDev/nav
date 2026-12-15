// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Native code, generated with Cranelift, for the specialisations whose
//! values are all numbers, booleans, `undefined` or `null`.
//!
//! In such a specialisation every value lives in a machine register: a
//! number is an `f64`, a boolean an `i8`, and `undefined` and `null` carry no
//! data. Strings and unions need heap values and dynamic dispatch, so their
//! specialisations stay in the interpreter; native code only calls native
//! code.
//!
//! The generated code reads and writes nothing but its own stack, the
//! [`NativeContext`], and the argument and result arrays of its entry point.
//! A wrong inference can therefore produce a wrong value, which the tests
//! compare against the reference interpreter, but cannot touch other memory.
//!
//! Limits work as in the interpreters: each call and each loop iteration
//! consumes fuel, each call checks the depth, and an error sets a status in
//! the context and returns through every frame. The code never traps.
//!
//! This is the only module of the crate allowed to use `unsafe`: to turn the
//! address of generated code into a function pointer, to call it, and to free
//! the code when the program is dropped.

#![allow(unsafe_code)]

use std::collections::HashMap;
use std::fmt;
use std::mem::offset_of;
use std::sync::{Mutex, PoisonError};

use cranelift_codegen::ir::condcodes::{FloatCC, IntCC};
use cranelift_codegen::ir::immediates::Ieee64;
use cranelift_codegen::ir::{
    self, AbiParam, BlockArg, FuncRef, InstBuilder, MemFlagsData, UserFuncName, types,
};
use cranelift_codegen::settings::{self, Configurable};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Variable};
use cranelift_jit::{JITBuilder, JITModule};
use cranelift_module::{FuncId as CodeId, Linkage, Module, default_libcall_names};

use crate::ast::{ArithOp, CompareOp, LogicalOp, SCRIPT};
use crate::infer::SpecId;
use crate::ir::{Expr, ExprKind, Spec, Stmt, Target, visit, walk_exprs, walk_stmts};
use crate::types::{Kind, TypeSet};
use crate::value::{JsValue, Value};
use crate::{Error, ErrorKind};

/// State shared by the interpreter and native code, read and written by the
/// generated code at the offsets of its fields.
#[repr(C)]
#[derive(Debug, Default)]
pub(crate) struct NativeContext {
    /// Calls and loop iterations left.
    pub(crate) fuel: i64,
    pub(crate) depth: i64,
    pub(crate) max_depth: i64,
    pub(crate) status: i64,
    /// The kind of the recorded script result plus one, or 0 when none.
    pub(crate) completion_kind: i64,
    pub(crate) completion_bits: u64,
}

pub(crate) const STATUS_OK: i64 = 0;
pub(crate) const STATUS_STEPS: i64 = 1;
pub(crate) const STATUS_DEPTH: i64 = 2;
pub(crate) const STATUS_UNREACHABLE: i64 = 3;

const FUEL: i32 = offset_of!(NativeContext, fuel) as i32;
const DEPTH: i32 = offset_of!(NativeContext, depth) as i32;
const MAX_DEPTH: i32 = offset_of!(NativeContext, max_depth) as i32;
const STATUS: i32 = offset_of!(NativeContext, status) as i32;
const COMPLETION_KIND: i32 = offset_of!(NativeContext, completion_kind) as i32;
const COMPLETION_BITS: i32 = offset_of!(NativeContext, completion_bits) as i32;

/// Every specialisation gets an entry point with this one signature: the
/// context, the arguments as 64-bit slots, and a slot for the result.
type Entry = unsafe extern "C" fn(*mut NativeContext, *const u64, *mut u64);

const FMOD: &str = "nav_js_fmod";

/// `%` on numbers, which Cranelift has no instruction for. It never panics.
extern "C" fn fmod(a: f64, b: f64) -> f64 {
    a % b
}

/// How a value of a type is held in machine code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Repr {
    Number,
    Bool,
    /// `undefined`, `null`, or a value that is never produced.
    Unit,
}

impl Repr {
    fn of(ty: TypeSet) -> Option<Self> {
        if ty.is_empty() {
            return Some(Self::Unit);
        }
        match ty.single()? {
            Kind::Number => Some(Self::Number),
            Kind::Boolean => Some(Self::Bool),
            Kind::Undefined | Kind::Null => Some(Self::Unit),
            Kind::String | Kind::Object | Kind::Function | Kind::Symbol => None,
        }
    }

    fn clif(self) -> ir::Type {
        match self {
            Self::Number => types::F64,
            Self::Bool | Self::Unit => types::I8,
        }
    }
}

/// Machine code for some specialisations of a program.
pub(crate) struct NativeCode {
    entries: Vec<Option<(Entry, usize)>>,
    /// Owns the code memory, freed on drop. Only touched while compiling and
    /// when dropped; the mutex makes the type shareable between threads.
    module: Mutex<Option<JITModule>>,
}

impl fmt::Debug for NativeCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NativeCode")
            .field("functions", &self.count())
            .finish()
    }
}

impl Drop for NativeCode {
    fn drop(&mut self) {
        let module = self
            .module
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(module) = module.take() {
            // SAFETY: `drop` has exclusive access to `self`, so no entry
            // point is running, and the entry points are dropped with it.
            unsafe { module.free_memory() };
        }
    }
}

fn internal(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::Internal, message)
}

fn jit_error(error: impl fmt::Display) -> Error {
    internal(format!("native code generation failed: {error}"))
}

impl NativeCode {
    /// Compiles every eligible specialisation. Returns `None` when none is
    /// eligible or when the host is not supported.
    pub(crate) fn compile(specs: &[Spec]) -> Result<Option<Self>, Error> {
        // Arguments and results are passed as the low bytes of 64-bit slots.
        if cfg!(target_endian = "big") {
            return Ok(None);
        }
        let eligible = eligible(specs);
        if !eligible.iter().any(|ok| *ok) {
            return Ok(None);
        }
        let Some(module) = new_module()? else {
            return Ok(None);
        };
        let mut native = Self {
            entries: Vec::new(),
            module: Mutex::new(Some(module)),
        };
        native.define(specs, &eligible)?;
        Ok(Some(native))
    }

    pub(crate) fn count(&self) -> usize {
        self.entries.iter().filter(|entry| entry.is_some()).count()
    }

    pub(crate) fn has(&self, id: SpecId) -> bool {
        matches!(self.entries.get(id), Some(Some(_)))
    }

    /// Runs specialisation `id` and returns the bits of its result. The
    /// caller converts arguments and result with the specialisation's types.
    pub(crate) fn call(
        &self,
        id: SpecId,
        args: &[JsValue],
        context: &mut NativeContext,
    ) -> Result<u64, Error> {
        let Some(Some((entry, params))) = self.entries.get(id) else {
            return Err(internal("no native code for this specialisation"));
        };
        if args.len() != *params {
            return Err(internal("native call with the wrong number of arguments"));
        }
        let slots: Vec<u64> = args.iter().map(to_bits).collect();
        let mut out = 0u64;
        context.status = STATUS_OK;
        // SAFETY: `entry` was generated for exactly this signature, in the
        // platform's C calling convention, and its code lives as long as
        // `self`. It reads `params` slots, which `slots` holds, writes one
        // slot to `out`, and accesses the context only at the offsets of its
        // fields.
        unsafe { entry(context, slots.as_ptr(), &mut out) };
        match context.status {
            STATUS_OK => Ok(out),
            STATUS_STEPS => Err(Error::new(
                ErrorKind::Limit,
                "the script ran for too many steps",
            )),
            STATUS_DEPTH => Err(Error::new(ErrorKind::Limit, "too much recursion")),
            _ => Err(internal("native code reached a call proved unreachable")),
        }
    }

    fn define(&mut self, specs: &[Spec], eligible: &[bool]) -> Result<(), Error> {
        let Some(module) = self
            .module
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .as_mut()
        else {
            return Err(internal("the native module is gone"));
        };
        let pointer = module.target_config().pointer_type();

        let mut fmod_signature = module.make_signature();
        fmod_signature.params.push(AbiParam::new(types::F64));
        fmod_signature.params.push(AbiParam::new(types::F64));
        fmod_signature.returns.push(AbiParam::new(types::F64));
        let fmod = module
            .declare_function(FMOD, Linkage::Import, &fmod_signature)
            .map_err(jit_error)?;

        let mut functions = vec![None; specs.len()];
        let mut entries = vec![None; specs.len()];
        for (id, spec) in specs.iter().enumerate() {
            if !eligible[id] {
                continue;
            }
            let signature = spec_signature(module, pointer, spec)?;
            functions[id] = Some(
                module
                    .declare_function(&format!("spec{id}"), Linkage::Local, &signature)
                    .map_err(jit_error)?,
            );
            let mut entry_signature = module.make_signature();
            for _ in 0..3 {
                entry_signature.params.push(AbiParam::new(pointer));
            }
            entries[id] = Some(
                module
                    .declare_function(&format!("entry{id}"), Linkage::Local, &entry_signature)
                    .map_err(jit_error)?,
            );
        }

        let mut context = module.make_context();
        let mut builder_context = FunctionBuilderContext::new();
        for (id, spec) in specs.iter().enumerate() {
            let (Some(code), Some(entry)) = (functions[id], entries[id]) else {
                continue;
            };
            context.func.signature = spec_signature(module, pointer, spec)?;
            context.func.name = UserFuncName::user(0, code.as_u32());
            let builder = FunctionBuilder::new(&mut context.func, &mut builder_context);
            let target = module.target_config();
            let codegen = Codegen {
                builder,
                module,
                specs,
                locals: &spec.locals,
                functions: &functions,
                fmod,
                func_refs: HashMap::new(),
                context: None,
                vars: Vec::new(),
                exit: None,
                ret: Repr::of(spec.ret).ok_or_else(|| internal("unrepresentable return"))?,
                loops: Vec::new(),
                is_script: id == SCRIPT,
            };
            codegen.function(spec, target)?;
            module
                .define_function(code, &mut context)
                .map_err(jit_error)?;
            module.clear_context(&mut context);

            let mut entry_signature = module.make_signature();
            for _ in 0..3 {
                entry_signature.params.push(AbiParam::new(pointer));
            }
            context.func.signature = entry_signature;
            context.func.name = UserFuncName::user(0, entry.as_u32());
            let builder = FunctionBuilder::new(&mut context.func, &mut builder_context);
            entry_point(builder, module, spec, code)?;
            module
                .define_function(entry, &mut context)
                .map_err(jit_error)?;
            module.clear_context(&mut context);
        }
        module.finalize_definitions().map_err(jit_error)?;

        self.entries = specs
            .iter()
            .zip(&entries)
            .map(|(spec, entry)| {
                entry.map(|entry| {
                    let address = module.get_finalized_function(entry);
                    // SAFETY: `entry` was defined with three pointer
                    // parameters and no result, in the platform's default
                    // calling convention, which is `extern "C"`.
                    let function = unsafe { std::mem::transmute::<*const u8, Entry>(address) };
                    (function, spec.params.len())
                })
            })
            .collect();
        Ok(())
    }
}

fn new_module() -> Result<Option<JITModule>, Error> {
    let mut flags = settings::builder();
    for (name, value) in [
        ("use_colocated_libcalls", "false"),
        ("is_pic", "false"),
        ("opt_level", "speed"),
        ("enable_verifier", "true"),
    ] {
        flags
            .set(name, value)
            .map_err(|error| internal(format!("Cranelift setting `{name}`: {error}")))?;
    }
    let Ok(isa_builder) = cranelift_native::builder() else {
        return Ok(None);
    };
    let isa = isa_builder
        .finish(settings::Flags::new(flags))
        .map_err(jit_error)?;
    let mut builder = JITBuilder::with_isa(isa, default_libcall_names());
    let fmod: extern "C" fn(f64, f64) -> f64 = fmod;
    builder.symbol(FMOD, fmod as *const u8);
    Ok(Some(JITModule::new(builder)))
}

fn spec_signature(
    module: &JITModule,
    pointer: ir::Type,
    spec: &Spec,
) -> Result<ir::Signature, Error> {
    let mut signature = module.make_signature();
    signature.params.push(AbiParam::new(pointer));
    for ty in &spec.params {
        let repr = Repr::of(*ty).ok_or_else(|| internal("unrepresentable parameter"))?;
        signature.params.push(AbiParam::new(repr.clif()));
    }
    let ret = Repr::of(spec.ret).ok_or_else(|| internal("unrepresentable return"))?;
    signature.returns.push(AbiParam::new(ret.clif()));
    Ok(signature)
}

fn to_bits(value: &JsValue) -> u64 {
    match value {
        JsValue::Number(number) => number.to_bits(),
        JsValue::Boolean(boolean) => u64::from(*boolean),
        JsValue::Undefined
        | JsValue::Null
        | JsValue::String(_)
        | JsValue::IllFormed(_)
        | JsValue::Object(_)
        | JsValue::Function(_)
        | JsValue::Symbol(_) => 0,
    }
}

/// Converts the bits returned for a value of type `ty` back to a value.
pub(crate) fn from_bits(ty: TypeSet, bits: u64) -> Option<JsValue> {
    Some(match ty.single()? {
        Kind::Number => JsValue::Number(f64::from_bits(bits)),
        Kind::Boolean => JsValue::Boolean(bits & 0xff != 0),
        Kind::Undefined => JsValue::Undefined,
        Kind::Null => JsValue::Null,
        Kind::String | Kind::Object | Kind::Function | Kind::Symbol => return None,
    })
}

/// The script result recorded in the context by native code.
pub(crate) fn completion(context: &NativeContext) -> Option<JsValue> {
    let index = usize::try_from(context.completion_kind)
        .ok()?
        .checked_sub(1)?;
    let kind = *Kind::ALL.get(index)?;
    from_bits(TypeSet::of(kind), context.completion_bits)
}

/// Which specialisations can be compiled: their values all have a machine
/// representation, every operation is one [`Codegen`] handles, and they only
/// call specialisations that can be compiled too.
fn eligible(specs: &[Spec]) -> Vec<bool> {
    let mut ok: Vec<bool> = specs.iter().map(locally_eligible).collect();
    loop {
        let mut changed = false;
        for (id, spec) in specs.iter().enumerate() {
            if ok[id] && calls_ineligible(spec, &ok) {
                ok[id] = false;
                changed = true;
            }
        }
        if !changed {
            return ok;
        }
    }
}

/// The statements [`Codegen::stmt`] compiles: plain loops, without labels.
fn stmt_supported(stmt: &Stmt) -> bool {
    match stmt {
        Stmt::While {
            test_first, labels, ..
        } => *test_first && labels.is_empty(),
        Stmt::For { labels, .. } => labels.is_empty(),
        Stmt::Switch { .. }
        | Stmt::Labeled { .. }
        | Stmt::Throw(_)
        | Stmt::Try { .. }
        | Stmt::Await { .. } => false,
        Stmt::Break(label) | Stmt::Continue(label) => label.is_none(),
        _ => true,
    }
}

fn locally_eligible(spec: &Spec) -> bool {
    if spec.uses_closures() {
        return false;
    }
    let mut statements = true;
    walk_stmts(&spec.body, &mut |stmt| statements &= stmt_supported(stmt));
    if !statements {
        return false;
    }
    if spec
        .locals
        .iter()
        .chain(spec.params.iter())
        .any(|ty| Repr::of(*ty).is_none())
        || Repr::of(spec.ret).is_none()
    {
        return false;
    }
    let mut ok = true;
    walk_exprs(&spec.body, &mut |root| {
        visit(root, &mut |expr| ok &= supported(expr));
    });
    ok
}

/// The operations [`Codegen::expr`] compiles, on representable values.
fn supported(expr: &Expr) -> bool {
    if Repr::of(expr.ty).is_none() {
        return false;
    }
    match &expr.kind {
        ExprKind::Const(value) => !matches!(
            value,
            Value::String(_) | Value::IllFormedString(_) | Value::Object(_) | Value::Function(_)
        ),
        ExprKind::Increment { from, .. } => *from == Some(Kind::Number),
        ExprKind::Same { kind, .. } => !kind.becomes_string(),
        ExprKind::Convert { to, from, .. } => *to != Target::String && !from.becomes_string(),
        ExprKind::Logical { op, test, .. } => {
            *op != LogicalOp::Nullish && test.is_some_and(|kind| !kind.becomes_string())
        }
        ExprKind::Arith { op, .. } => matches!(
            op,
            ArithOp::Add | ArithOp::Sub | ArithOp::Mul | ArithOp::Div | ArithOp::Rem
        ),
        ExprKind::Local(_)
        | ExprKind::Assign { .. }
        | ExprKind::NumberCompare { .. }
        | ExprKind::Negate(_)
        | ExprKind::Not(_)
        | ExprKind::Conditional { .. }
        | ExprKind::Call { .. }
        | ExprKind::Unreachable(_) => true,
        ExprKind::Concat { .. }
        | ExprKind::StringCompare { .. }
        | ExprKind::Load { .. }
        | ExprKind::Store { .. }
        | ExprKind::IncrementPlace { .. }
        | ExprKind::Closure { .. }
        | ExprKind::Global(_)
        | ExprKind::Unbound(_)
        | ExprKind::Fail(_)
        | ExprKind::Sequence(_)
        | ExprKind::OptionalChain(_)
        | ExprKind::Optional(_)
        | ExprKind::Delete { .. }
        | ExprKind::New { .. }
        | ExprKind::Class(_)
        | ExprKind::Intrinsic { .. }
        | ExprKind::SuperCall { .. }
        | ExprKind::SuperMember { .. }
        | ExprKind::InitFields { .. }
        | ExprKind::DefineField { .. }
        | ExprKind::FunctionObject { .. }
        | ExprKind::This { .. }
        | ExprKind::CallValue { .. }
        | ExprKind::CallMethod { .. }
        | ExprKind::NewObject { .. }
        | ExprKind::NewArray(_)
        | ExprKind::GetProp { .. }
        | ExprKind::SetProp { .. }
        | ExprKind::IncrementProp { .. }
        | ExprKind::TypeOf { .. }
        | ExprKind::Dynamic { .. } => false,
    }
}

fn calls_ineligible(spec: &Spec, ok: &[bool]) -> bool {
    let mut found = false;
    walk_exprs(&spec.body, &mut |root| {
        visit(root, &mut |expr| {
            if let ExprKind::Call { spec, .. } = &expr.kind
                && !ok.get(*spec).copied().unwrap_or(false)
            {
                found = true;
            }
        });
    });
    found
}

/// The entry point: loads the arguments from their slots, calls the
/// specialisation and stores its result.
fn entry_point(
    mut builder: FunctionBuilder<'_>,
    module: &mut JITModule,
    spec: &Spec,
    code: CodeId,
) -> Result<(), Error> {
    let block = builder.create_block();
    builder.append_block_params_for_function_params(block);
    builder.switch_to_block(block);
    let params = builder.block_params(block).to_vec();
    let (context, slots, out) = (params[0], params[1], params[2]);
    let mut args = vec![context];
    for (index, ty) in spec.params.iter().enumerate() {
        let repr = Repr::of(*ty).ok_or_else(|| internal("unrepresentable parameter"))?;
        let offset = i32::try_from(index * 8).map_err(|_| internal("too many parameters"))?;
        args.push(
            builder
                .ins()
                .load(repr.clif(), MemFlagsData::trusted(), slots, offset),
        );
    }
    let callee = module.declare_func_in_func(code, builder.func);
    let call = builder.ins().call(callee, &args);
    let result = builder.inst_results(call)[0];
    builder.ins().store(MemFlagsData::trusted(), result, out, 0);
    builder.ins().return_(&[]);
    builder.seal_all_blocks();
    builder.finalize(module.target_config());
    Ok(())
}

/// Translates one specialisation to Cranelift IR.
struct Codegen<'a, 'b> {
    builder: FunctionBuilder<'b>,
    module: &'a mut JITModule,
    specs: &'a [Spec],
    locals: &'a [TypeSet],
    functions: &'a [Option<CodeId>],
    fmod: CodeId,
    func_refs: HashMap<Option<SpecId>, FuncRef>,
    context: Option<ir::Value>,
    vars: Vec<Variable>,
    exit: Option<ir::Block>,
    ret: Repr,
    /// The `continue` and `break` targets of the enclosing loops.
    loops: Vec<(ir::Block, ir::Block)>,
    is_script: bool,
}

fn unsupported() -> Error {
    internal("an operation reached native code generation without being supported")
}

impl Codegen<'_, '_> {
    fn function(
        mut self,
        spec: &Spec,
        target: cranelift_codegen::isa::TargetFrontendConfig,
    ) -> Result<(), Error> {
        let entry = self.builder.create_block();
        self.builder.append_block_params_for_function_params(entry);
        self.builder.switch_to_block(entry);
        let params = self.builder.block_params(entry).to_vec();
        self.context = Some(params[0]);

        let exit = self.builder.create_block();
        self.builder.append_block_param(exit, self.ret.clif());
        self.exit = Some(exit);

        // Every slot gets a value at entry: its argument or a zero.
        for (index, ty) in spec.locals.iter().enumerate() {
            let repr = Repr::of(*ty).ok_or_else(|| internal("unrepresentable variable"))?;
            let var = self.builder.declare_var(repr.clif());
            let initial = match params.get(index + 1) {
                Some(param) if index < spec.params.len() => *param,
                _ => self.zero(repr),
            };
            self.builder.def_var(var, initial);
            self.vars.push(var);
        }

        if !self.is_script {
            let context = self.context()?;
            let depth = self.load(DEPTH)?;
            let depth = self.builder.ins().iadd_imm_s(depth, 1);
            self.builder
                .ins()
                .store(MemFlagsData::trusted(), depth, context, DEPTH);
            let max = self.load(MAX_DEPTH)?;
            let over = self
                .builder
                .ins()
                .icmp(IntCC::SignedGreaterThan, depth, max);
            self.fail_if(over, STATUS_DEPTH)?;
        }
        self.tick()?;
        self.stmts(&spec.body)?;
        let dummy = self.zero(self.ret);
        self.jump(exit, dummy);

        self.builder.switch_to_block(exit);
        let value = self.builder.block_params(exit)[0];
        if !self.is_script {
            let context = self.context()?;
            let depth = self.load(DEPTH)?;
            let depth = self.builder.ins().iadd_imm_s(depth, -1);
            self.builder
                .ins()
                .store(MemFlagsData::trusted(), depth, context, DEPTH);
        }
        self.builder.ins().return_(&[value]);
        self.builder.seal_all_blocks();
        self.builder.finalize(target);
        Ok(())
    }

    fn context(&self) -> Result<ir::Value, Error> {
        self.context.ok_or_else(|| internal("no context parameter"))
    }

    fn exit(&self) -> Result<ir::Block, Error> {
        self.exit.ok_or_else(|| internal("no exit block"))
    }

    fn load(&mut self, offset: i32) -> Result<ir::Value, Error> {
        let context = self.context()?;
        Ok(self
            .builder
            .ins()
            .load(types::I64, MemFlagsData::trusted(), context, offset))
    }

    fn zero(&mut self, repr: Repr) -> ir::Value {
        match repr {
            Repr::Number => self.builder.ins().f64const(Ieee64::with_float(0.0)),
            Repr::Bool | Repr::Unit => self.builder.ins().iconst(types::I8, 0),
        }
    }

    fn number(&mut self, value: f64) -> ir::Value {
        self.builder.ins().f64const(Ieee64::with_float(value))
    }

    fn jump(&mut self, block: ir::Block, value: ir::Value) {
        self.builder.ins().jump(block, &[BlockArg::Value(value)]);
    }

    /// Ends the current block and continues in a fresh one, unreachable
    /// unless something jumps to it.
    fn fresh_block(&mut self) {
        let block = self.builder.create_block();
        self.builder.switch_to_block(block);
    }

    /// Sets `status` and returns from the function when `condition` holds.
    fn fail_if(&mut self, condition: ir::Value, status: i64) -> Result<(), Error> {
        let fail = self.builder.create_block();
        let next = self.builder.create_block();
        self.builder.ins().brif(condition, fail, &[], next, &[]);
        self.builder.switch_to_block(fail);
        self.fail(status)?;
        self.builder.switch_to_block(next);
        Ok(())
    }

    /// Sets `status` and returns from the function; the current block ends.
    fn fail(&mut self, status: i64) -> Result<(), Error> {
        let context = self.context()?;
        let exit = self.exit()?;
        let code = self.builder.ins().iconst(types::I64, status);
        self.builder
            .ins()
            .store(MemFlagsData::trusted(), code, context, STATUS);
        let dummy = self.zero(self.ret);
        self.jump(exit, dummy);
        Ok(())
    }

    /// Consumes one unit of fuel.
    fn tick(&mut self) -> Result<(), Error> {
        let context = self.context()?;
        let fuel = self.load(FUEL)?;
        let fuel = self.builder.ins().iadd_imm_s(fuel, -1);
        self.builder
            .ins()
            .store(MemFlagsData::trusted(), fuel, context, FUEL);
        let exhausted = self
            .builder
            .ins()
            .icmp_imm_s(IntCC::SignedLessThan, fuel, 0);
        self.fail_if(exhausted, STATUS_STEPS)
    }

    fn stmts(&mut self, stmts: &[Stmt]) -> Result<(), Error> {
        for stmt in stmts {
            self.stmt(stmt)?;
        }
        Ok(())
    }

    fn stmt(&mut self, stmt: &Stmt) -> Result<(), Error> {
        match stmt {
            Stmt::Expr { value, record } => {
                let result = self.expr(value)?;
                if *record && let Some(kind) = value.ty.single() {
                    self.record(kind, result)?;
                }
            }
            Stmt::Set { local, value } => {
                let repr = self.local_repr(*local)?;
                let result = self.expr_as(value, repr)?;
                self.builder.def_var(self.vars[*local], result);
            }
            Stmt::If {
                condition,
                then,
                otherwise,
            } => {
                let condition = self.expr_as(condition, Repr::Bool)?;
                let then_block = self.builder.create_block();
                let else_block = self.builder.create_block();
                let merge = self.builder.create_block();
                self.builder
                    .ins()
                    .brif(condition, then_block, &[], else_block, &[]);
                self.builder.switch_to_block(then_block);
                self.stmts(then)?;
                self.builder.ins().jump(merge, &[]);
                self.builder.switch_to_block(else_block);
                self.stmts(otherwise)?;
                self.builder.ins().jump(merge, &[]);
                self.builder.switch_to_block(merge);
            }
            Stmt::Switch { .. }
            | Stmt::Labeled { .. }
            | Stmt::Throw(_)
            | Stmt::Try { .. }
            | Stmt::Await { .. } => {
                return Err(unsupported());
            }
            Stmt::While {
                condition, body, ..
            } => {
                let header = self.builder.create_block();
                let body_block = self.builder.create_block();
                let done = self.builder.create_block();
                self.builder.ins().jump(header, &[]);
                self.builder.switch_to_block(header);
                let condition = self.expr_as(condition, Repr::Bool)?;
                self.builder
                    .ins()
                    .brif(condition, body_block, &[], done, &[]);
                self.builder.switch_to_block(body_block);
                self.tick()?;
                self.loops.push((header, done));
                self.stmts(body)?;
                self.loops.pop();
                self.builder.ins().jump(header, &[]);
                self.builder.switch_to_block(done);
            }
            Stmt::Init { .. } | Stmt::Enter { .. } => return Err(unsupported()),
            Stmt::For {
                init,
                condition,
                update,
                body,
                ..
            } => {
                self.stmts(init)?;
                let header = self.builder.create_block();
                let body_block = self.builder.create_block();
                let update_block = self.builder.create_block();
                let done = self.builder.create_block();
                self.builder.ins().jump(header, &[]);
                self.builder.switch_to_block(header);
                match condition {
                    Some(condition) => {
                        let condition = self.expr_as(condition, Repr::Bool)?;
                        self.builder
                            .ins()
                            .brif(condition, body_block, &[], done, &[]);
                    }
                    None => {
                        self.builder.ins().jump(body_block, &[]);
                    }
                }
                self.builder.switch_to_block(body_block);
                self.tick()?;
                self.loops.push((update_block, done));
                self.stmts(body)?;
                self.loops.pop();
                self.builder.ins().jump(update_block, &[]);
                self.builder.switch_to_block(update_block);
                if let Some(update) = update {
                    self.expr(update)?;
                }
                self.builder.ins().jump(header, &[]);
                self.builder.switch_to_block(done);
            }
            Stmt::Return(value) => {
                let result = self.expr_as(value, self.ret)?;
                let exit = self.exit()?;
                self.jump(exit, result);
                self.fresh_block();
            }
            Stmt::Break(_) | Stmt::Continue(_) => {
                let Some(&(continue_block, break_block)) = self.loops.last() else {
                    return Err(internal("`break` or `continue` outside a loop"));
                };
                let target = if matches!(stmt, Stmt::Break(_)) {
                    break_block
                } else {
                    continue_block
                };
                self.builder.ins().jump(target, &[]);
                self.fresh_block();
            }
        }
        Ok(())
    }

    fn local_repr(&self, local: usize) -> Result<Repr, Error> {
        self.locals
            .get(local)
            .copied()
            .and_then(Repr::of)
            .ok_or_else(|| internal("unrepresentable variable"))
    }

    /// Stores the script result in the context.
    fn record(&mut self, kind: Kind, value: ir::Value) -> Result<(), Error> {
        let context = self.context()?;
        let code = self.builder.ins().iconst(types::I64, kind as i64 + 1);
        self.builder
            .ins()
            .store(MemFlagsData::trusted(), code, context, COMPLETION_KIND);
        let bits = match Repr::of(TypeSet::of(kind)).ok_or_else(unsupported)? {
            Repr::Number => value,
            Repr::Bool | Repr::Unit => self.builder.ins().uextend(types::I64, value),
        };
        self.builder
            .ins()
            .store(MemFlagsData::trusted(), bits, context, COMPLETION_BITS);
        Ok(())
    }

    /// Compiles `expr` for a slot of representation `repr`. An expression
    /// that never produces a value still needs a value of that type for the
    /// IR to be well formed: it gets a zero, never used at run time.
    fn expr_as(&mut self, expr: &Expr, repr: Repr) -> Result<ir::Value, Error> {
        let value = self.expr(expr)?;
        if expr.ty.is_empty() {
            return Ok(self.zero(repr));
        }
        if Repr::of(expr.ty) != Some(repr) {
            return Err(internal("mismatched representations in native code"));
        }
        Ok(value)
    }

    fn expr(&mut self, expr: &Expr) -> Result<ir::Value, Error> {
        Ok(match &expr.kind {
            ExprKind::Const(value) => match value {
                Value::Number(number) => self.number(*number),
                Value::Boolean(boolean) => {
                    self.builder.ins().iconst(types::I8, i64::from(*boolean))
                }
                Value::Undefined | Value::Null => self.builder.ins().iconst(types::I8, 0),
                Value::String(_)
                | Value::IllFormedString(_)
                | Value::Object(_)
                | Value::Function(_)
                | Value::Symbol(_) => {
                    return Err(unsupported());
                }
            },
            ExprKind::Local(local) => self.builder.use_var(self.vars[*local]),
            ExprKind::Assign { local, value } => {
                let repr = self.local_repr(*local)?;
                let result = self.expr_as(value, repr)?;
                self.builder.def_var(self.vars[*local], result);
                result
            }
            ExprKind::Increment {
                local,
                delta,
                prefix,
                from: Some(Kind::Number),
            } => {
                let old = self.builder.use_var(self.vars[*local]);
                let delta = self.number(*delta);
                let new = self.builder.ins().fadd(old, delta);
                self.builder.def_var(self.vars[*local], new);
                if *prefix { new } else { old }
            }
            ExprKind::Arith { op, left, right } => {
                let left = self.expr_as(left, Repr::Number)?;
                let right = self.expr_as(right, Repr::Number)?;
                match op {
                    ArithOp::Add => self.builder.ins().fadd(left, right),
                    ArithOp::Sub => self.builder.ins().fsub(left, right),
                    ArithOp::Mul => self.builder.ins().fmul(left, right),
                    ArithOp::Div => self.builder.ins().fdiv(left, right),
                    ArithOp::Rem => self.remainder(left, right)?,
                    _ => return Err(unsupported()),
                }
            }
            ExprKind::NumberCompare { op, left, right } => {
                let left = self.expr_as(left, Repr::Number)?;
                let right = self.expr_as(right, Repr::Number)?;
                // Ordered comparisons: any comparison with NaN is false.
                let condition = match op {
                    CompareOp::Lt => FloatCC::LessThan,
                    CompareOp::Gt => FloatCC::GreaterThan,
                    CompareOp::Le => FloatCC::LessThanOrEqual,
                    CompareOp::Ge => FloatCC::GreaterThanOrEqual,
                };
                self.builder.ins().fcmp(condition, left, right)
            }
            ExprKind::Same {
                kind,
                negate,
                left,
                right,
            } => match kind {
                Kind::Number => {
                    let left = self.expr_as(left, Repr::Number)?;
                    let right = self.expr_as(right, Repr::Number)?;
                    // `NaN === NaN` is false and `NaN !== NaN` is true.
                    let condition = if *negate {
                        FloatCC::NotEqual
                    } else {
                        FloatCC::Equal
                    };
                    self.builder.ins().fcmp(condition, left, right)
                }
                Kind::Boolean => {
                    let left = self.expr_as(left, Repr::Bool)?;
                    let right = self.expr_as(right, Repr::Bool)?;
                    let condition = if *negate {
                        IntCC::NotEqual
                    } else {
                        IntCC::Equal
                    };
                    self.builder.ins().icmp(condition, left, right)
                }
                Kind::Undefined | Kind::Null => {
                    self.expr(left)?;
                    self.expr(right)?;
                    self.builder.ins().iconst(types::I8, i64::from(!*negate))
                }
                Kind::String | Kind::Object | Kind::Function | Kind::Symbol => {
                    return Err(unsupported());
                }
            },
            ExprKind::Negate(operand) => {
                let operand = self.expr_as(operand, Repr::Number)?;
                self.builder.ins().fneg(operand)
            }
            ExprKind::Not(operand) => {
                let operand = self.expr_as(operand, Repr::Bool)?;
                self.builder.ins().bxor_imm_u(operand, 1)
            }
            ExprKind::Convert { to, from, value } => {
                let operand = self.expr(value)?;
                self.convert(*to, *from, operand)?
            }
            ExprKind::Logical {
                op,
                test: Some(kind),
                left,
                right,
            } => self.logical(*op, *kind, expr.ty, left, right)?,
            ExprKind::Conditional {
                condition,
                then,
                otherwise,
            } => {
                let repr = Repr::of(expr.ty).ok_or_else(unsupported)?;
                let condition = self.expr_as(condition, Repr::Bool)?;
                let then_block = self.builder.create_block();
                let else_block = self.builder.create_block();
                let merge = self.builder.create_block();
                let result = self.builder.append_block_param(merge, repr.clif());
                self.builder
                    .ins()
                    .brif(condition, then_block, &[], else_block, &[]);
                self.builder.switch_to_block(then_block);
                let value = self.expr_as(then, repr)?;
                self.jump(merge, value);
                self.builder.switch_to_block(else_block);
                let value = self.expr_as(otherwise, repr)?;
                self.jump(merge, value);
                self.builder.switch_to_block(merge);
                result
            }
            ExprKind::Call { spec, args, extra } => self.call(*spec, args, extra)?,
            ExprKind::Unreachable(operands) => {
                for operand in operands {
                    self.expr(operand)?;
                }
                self.fail(STATUS_UNREACHABLE)?;
                self.fresh_block();
                self.zero(Repr::Unit)
            }
            _ => return Err(unsupported()),
        })
    }

    fn truthy(&mut self, kind: Kind, value: ir::Value) -> Result<ir::Value, Error> {
        Ok(match kind {
            Kind::Number => {
                let zero = self.number(0.0);
                // False for 0, -0 and NaN.
                self.builder
                    .ins()
                    .fcmp(FloatCC::OrderedNotEqual, value, zero)
            }
            Kind::Boolean => value,
            Kind::Undefined | Kind::Null => self.builder.ins().iconst(types::I8, 0),
            Kind::String | Kind::Object | Kind::Function | Kind::Symbol => {
                return Err(unsupported());
            }
        })
    }

    fn convert(&mut self, to: Target, from: Kind, value: ir::Value) -> Result<ir::Value, Error> {
        Ok(match (to, from) {
            (Target::Number, Kind::Number) | (Target::Boolean, Kind::Boolean) => value,
            (Target::Number, Kind::Boolean) => {
                let one = self.number(1.0);
                let zero = self.number(0.0);
                self.builder.ins().select(value, one, zero)
            }
            (Target::Number, Kind::Undefined) => self.number(f64::NAN),
            (Target::Number, Kind::Null) => self.number(0.0),
            (Target::Boolean, kind) => self.truthy(kind, value)?,
            (Target::String, _)
            | (Target::Number, Kind::String | Kind::Object | Kind::Function | Kind::Symbol) => {
                return Err(unsupported());
            }
        })
    }

    fn logical(
        &mut self,
        op: LogicalOp,
        kind: Kind,
        ty: TypeSet,
        left: &Expr,
        right: &Expr,
    ) -> Result<ir::Value, Error> {
        let repr = Repr::of(ty).ok_or_else(unsupported)?;
        let value = self.expr(left)?;
        let truthy = self.truthy(kind, value)?;
        // The left value is the result only when it is falsy for `&&` and
        // truthy for `||`; `undefined` and `null` are never truthy.
        let kept = match op {
            LogicalOp::And => left.ty,
            LogicalOp::Or => left.ty.without(Kind::Undefined).without(Kind::Null),
            LogicalOp::Nullish => return Err(unsupported()),
        };
        let value = if kept.is_empty() {
            self.zero(repr)
        } else if Repr::of(left.ty) == Some(repr) {
            value
        } else {
            return Err(internal("mismatched representations in a logical operator"));
        };
        let right_block = self.builder.create_block();
        let merge = self.builder.create_block();
        let result = self.builder.append_block_param(merge, repr.clif());
        let keep = [BlockArg::Value(value)];
        match op {
            LogicalOp::And => self
                .builder
                .ins()
                .brif(truthy, right_block, &[], merge, &keep),
            LogicalOp::Or => self
                .builder
                .ins()
                .brif(truthy, merge, &keep, right_block, &[]),
            LogicalOp::Nullish => return Err(unsupported()),
        };
        self.builder.switch_to_block(right_block);
        let value = self.expr_as(right, repr)?;
        self.jump(merge, value);
        self.builder.switch_to_block(merge);
        Ok(result)
    }

    /// `left % right`. When both are integers below 2^53 and `right` is
    /// positive, the usual case (`i % 2`, `n % 1000003`), an integer
    /// remainder; otherwise the `fmod` helper. Both are exact and take the
    /// sign of the dividend, so a zero remainder of a negative dividend, or
    /// of `-0`, is `-0`. The integer division never sees a zero divisor.
    fn remainder(&mut self, left: ir::Value, right: ir::Value) -> Result<ir::Value, Error> {
        let integer = self.builder.create_block();
        let other = self.builder.create_block();
        let merge = self.builder.create_block();
        let result = self.builder.append_block_param(merge, types::F64);

        let b = &mut self.builder;
        let dividend = b.ins().fcvt_to_sint_sat(types::I64, left);
        let divisor = b.ins().fcvt_to_sint_sat(types::I64, right);
        // NaN, infinities and fractions do not come back equal; beyond 2^53
        // a saturated conversion could, so the size is checked too.
        let dividend_back = b.ins().fcvt_from_sint(types::F64, dividend);
        let divisor_back = b.ins().fcvt_from_sint(types::F64, divisor);
        let exact_dividend = b.ins().fcmp(FloatCC::Equal, dividend_back, left);
        let exact_divisor = b.ins().fcmp(FloatCC::Equal, divisor_back, right);
        let positive = b.ins().icmp_imm_s(IntCC::SignedGreaterThan, divisor, 0);
        let limit = b.ins().f64const(9_007_199_254_740_992.0);
        let dividend_size = b.ins().fabs(left);
        let divisor_size = b.ins().fabs(right);
        let small_dividend = b.ins().fcmp(FloatCC::LessThan, dividend_size, limit);
        let small_divisor = b.ins().fcmp(FloatCC::LessThan, divisor_size, limit);
        let exact = b.ins().band(exact_dividend, exact_divisor);
        let small = b.ins().band(small_dividend, small_divisor);
        let fast = b.ins().band(exact, small);
        let fast = b.ins().band(fast, positive);
        b.ins().brif(fast, integer, &[], other, &[]);

        self.builder.switch_to_block(integer);
        let b = &mut self.builder;
        let remainder = b.ins().srem(dividend, divisor);
        let value = b.ins().fcvt_from_sint(types::F64, remainder);
        let bits = b.ins().bitcast(types::I64, MemFlagsData::new(), left);
        let negative = b.ins().icmp_imm_s(IntCC::SignedLessThan, bits, 0);
        let zero = b.ins().icmp_imm_s(IntCC::Equal, remainder, 0);
        let negative_zero = b.ins().band(negative, zero);
        let minus_zero = b.ins().f64const(-0.0);
        let value = b.ins().select(negative_zero, minus_zero, value);
        self.jump(merge, value);

        self.builder.switch_to_block(other);
        let fmod = self.func_ref(None)?;
        let call = self.builder.ins().call(fmod, &[left, right]);
        let value = self.builder.inst_results(call)[0];
        self.jump(merge, value);

        self.builder.switch_to_block(merge);
        Ok(result)
    }

    /// The reference to a callee in this function: a specialisation, or the
    /// `fmod` helper for `None`.
    fn func_ref(&mut self, spec: Option<SpecId>) -> Result<FuncRef, Error> {
        if let Some(func_ref) = self.func_refs.get(&spec) {
            return Ok(*func_ref);
        }
        let code = match spec {
            Some(id) => self
                .functions
                .get(id)
                .copied()
                .flatten()
                .ok_or_else(|| internal("call to a specialisation without native code"))?,
            None => self.fmod,
        };
        let func_ref = self.module.declare_func_in_func(code, self.builder.func);
        self.func_refs.insert(spec, func_ref);
        Ok(func_ref)
    }

    fn call(&mut self, id: SpecId, args: &[Expr], extra: &[Expr]) -> Result<ir::Value, Error> {
        let callee = self
            .specs
            .get(id)
            .ok_or_else(|| internal("call to a missing specialisation"))?;
        if args.len() != callee.params.len() {
            return Err(internal("call with the wrong number of arguments"));
        }
        let mut values = vec![self.context()?];
        for (arg, ty) in args.iter().zip(callee.params.iter()) {
            let repr = Repr::of(*ty).ok_or_else(unsupported)?;
            values.push(self.expr_as(arg, repr)?);
        }
        for arg in extra {
            self.expr(arg)?;
        }
        let func_ref = self.func_ref(Some(id))?;
        let call = self.builder.ins().call(func_ref, &values);
        let result = self.builder.inst_results(call)[0];
        // A limit reached in the callee unwinds this frame too, keeping the
        // status the callee set.
        let status = self.load(STATUS)?;
        let exit = self.exit()?;
        let next = self.builder.create_block();
        let dummy = self.zero(self.ret);
        self.builder
            .ins()
            .brif(status, exit, &[BlockArg::Value(dummy)], next, &[]);
        self.builder.switch_to_block(next);
        Ok(result)
    }
}
