// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A readable listing of the specialisations, for tests and diagnostics.
//!
//! Typed operations are written with their type (`num.add`, `str.concat`,
//! `to_string<number>`) and dynamic ones with `dyn.`, so the listing shows
//! what the inference proved.

use std::fmt::Write;

use crate::ast::SCRIPT;
use crate::ir::{Catch, Expr, ExprKind, FunctionInfo, Place, PropKey, Spec, Stmt};
use crate::types::Kind;

pub(crate) fn program(specs: &[Spec], functions: &[FunctionInfo]) -> String {
    let mut out = String::new();
    for (index, spec) in specs.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        let printer = Printer {
            specs,
            functions,
            info: &functions[spec.func],
        };
        printer.spec(&mut out, spec);
    }
    out
}

struct Printer<'a> {
    specs: &'a [Spec],
    functions: &'a [FunctionInfo],
    info: &'a FunctionInfo,
}

impl Printer<'_> {
    fn spec(&self, out: &mut String, spec: &Spec) {
        if spec.func == SCRIPT {
            out.push_str("<script>\n");
        } else {
            let params: Vec<String> = (0..self.info.params)
                .map(|local| self.local(local))
                .collect();
            let _ = writeln!(
                out,
                "{}({}) -> {}",
                self.spec_name(spec),
                params.join(", "),
                spec.ret
            );
        }
        let locals: Vec<String> = (self.info.params..spec.locals.len())
            .map(|local| format!("{}: {}", self.local(local), spec.locals[local]))
            .collect();
        if !locals.is_empty() {
            let _ = writeln!(out, "  let {}", locals.join(", "));
        }
        self.stmts(out, &spec.body, 1);
    }

    fn spec_name(&self, spec: &Spec) -> String {
        let name = &self.functions[spec.func].name;
        if spec.params.is_empty() {
            return name.to_string();
        }
        let params: Vec<String> = spec.params.iter().map(ToString::to_string).collect();
        format!("{name}<{}>", params.join(", "))
    }

    /// The name of a slot, with its index when several slots share it.
    fn local(&self, local: usize) -> String {
        let name = &self.info.locals[local];
        if self
            .info
            .locals
            .iter()
            .filter(|other| *other == name)
            .count()
            > 1
        {
            format!("{name}#{local}")
        } else {
            name.to_string()
        }
    }

    fn stmts(&self, out: &mut String, stmts: &[Stmt], depth: usize) {
        for stmt in stmts {
            self.stmt(out, stmt, depth);
        }
    }

    fn stmt(&self, out: &mut String, stmt: &Stmt, depth: usize) {
        let indent = "  ".repeat(depth);
        match stmt {
            Stmt::Expr { value, .. } => {
                let _ = writeln!(out, "{indent}{}", self.expr(value));
            }
            Stmt::Set { local, value } => {
                let _ = writeln!(out, "{indent}{} = {}", self.local(*local), self.expr(value));
            }
            Stmt::Init { local, value, .. } => {
                let _ = writeln!(
                    out,
                    "{indent}init cell {} = {}",
                    self.local(*local),
                    self.expr(value)
                );
            }
            Stmt::Enter { locals, global } => {
                let names: Vec<String> = locals.iter().map(|local| self.local(*local)).collect();
                let kind = if *global { "global cells" } else { "cells" };
                let _ = writeln!(out, "{indent}new {kind} {}", names.join(", "));
            }
            Stmt::If {
                condition,
                then,
                otherwise,
            } => {
                let _ = writeln!(out, "{indent}if {} {{", self.expr(condition));
                self.stmts(out, then, depth + 1);
                if !otherwise.is_empty() {
                    let _ = writeln!(out, "{indent}}} else {{");
                    self.stmts(out, otherwise, depth + 1);
                }
                let _ = writeln!(out, "{indent}}}");
            }
            Stmt::While {
                condition,
                body,
                test_first,
                labels,
            } => {
                let labels: String = labels.iter().map(|label| format!("{label}: ")).collect();
                if *test_first {
                    let _ = writeln!(out, "{indent}{labels}while {} {{", self.expr(condition));
                    self.stmts(out, body, depth + 1);
                    let _ = writeln!(out, "{indent}}}");
                } else {
                    let _ = writeln!(out, "{indent}{labels}do {{");
                    self.stmts(out, body, depth + 1);
                    let _ = writeln!(out, "{indent}}} while {}", self.expr(condition));
                }
            }
            Stmt::Switch {
                discriminant,
                cases,
                ..
            } => {
                let _ = writeln!(out, "{indent}switch {} {{", self.expr(discriminant));
                for (test, body) in cases {
                    match test {
                        Some(test) => {
                            let _ = writeln!(out, "{indent}case {}:", self.expr(test));
                        }
                        None => {
                            let _ = writeln!(out, "{indent}default:");
                        }
                    }
                    self.stmts(out, body, depth + 1);
                }
                let _ = writeln!(out, "{indent}}}");
            }
            Stmt::Labeled { label, body } => {
                let _ = writeln!(out, "{indent}{label}: {{");
                self.stmts(out, body, depth + 1);
                let _ = writeln!(out, "{indent}}}");
            }
            Stmt::For {
                init,
                condition,
                update,
                body,
                ..
            } => {
                let init: Vec<String> = init.iter().map(|stmt| self.inline(stmt)).collect();
                let condition = condition
                    .as_ref()
                    .map(|condition| self.expr(condition))
                    .unwrap_or_default();
                let update = update
                    .as_ref()
                    .map(|update| self.expr(update))
                    .unwrap_or_default();
                let _ = writeln!(
                    out,
                    "{indent}for {}; {condition}; {update} {{",
                    init.join(", ")
                );
                self.stmts(out, body, depth + 1);
                let _ = writeln!(out, "{indent}}}");
            }
            Stmt::Return(value) => {
                let _ = writeln!(out, "{indent}return {}", self.expr(value));
            }
            Stmt::Throw(value) => {
                let _ = writeln!(out, "{indent}throw {}", self.expr(value));
            }
            Stmt::Await { local, value } => {
                let _ = writeln!(
                    out,
                    "{indent}{} = await {}",
                    self.local(*local),
                    self.expr(value)
                );
            }
            Stmt::Try {
                body,
                catch,
                finalizer,
            } => {
                let _ = writeln!(out, "{indent}try");
                self.stmts(out, body, depth + 1);
                if let Some(Catch {
                    param,
                    body: handler,
                }) = catch
                {
                    match param {
                        Some((local, _)) => {
                            let _ = writeln!(out, "{indent}catch {}", self.local(*local));
                        }
                        None => {
                            let _ = writeln!(out, "{indent}catch");
                        }
                    }
                    self.stmts(out, handler, depth + 1);
                }
                if let Some(finalizer) = finalizer {
                    let _ = writeln!(out, "{indent}finally");
                    self.stmts(out, finalizer, depth + 1);
                }
            }
            Stmt::Break(label) => {
                let label = label
                    .as_ref()
                    .map(|label| format!(" {label}"))
                    .unwrap_or_default();
                let _ = writeln!(out, "{indent}break{label}");
            }
            Stmt::Continue(label) => {
                let label = label
                    .as_ref()
                    .map(|label| format!(" {label}"))
                    .unwrap_or_default();
                let _ = writeln!(out, "{indent}continue{label}");
            }
        }
    }

    /// A statement of a `for` header.
    fn inline(&self, stmt: &Stmt) -> String {
        match stmt {
            Stmt::Expr { value, .. } => self.expr(value),
            Stmt::Set { local, value } => format!("{} = {}", self.local(*local), self.expr(value)),
            Stmt::Init { local, value, .. } => {
                format!("init cell {} = {}", self.local(*local), self.expr(value))
            }
            Stmt::Enter { locals, .. } => {
                let names: Vec<String> = locals.iter().map(|local| self.local(*local)).collect();
                format!("new cells {}", names.join(", "))
            }
            _ => String::from("?"),
        }
    }

    fn key(&self, key: &PropKey) -> String {
        match key {
            PropKey::Static(key) => format!("{:?}", key.name),
            PropKey::Computed(expr) => self.expr(expr),
        }
    }

    fn list(&self, exprs: &[Expr]) -> String {
        exprs
            .iter()
            .map(|expr| self.expr(expr))
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn expr(&self, expr: &Expr) -> String {
        match &expr.kind {
            ExprKind::Const(value) => value.to_string(),
            ExprKind::Local(local) => self.local(*local),
            ExprKind::Assign { local, value } => {
                format!("({} = {})", self.local(*local), self.expr(value))
            }
            ExprKind::Increment {
                local,
                delta,
                prefix,
                from,
            } => {
                let name = self.local(*local);
                let symbol = if *delta > 0.0 { "++" } else { "--" };
                let update = if *prefix {
                    format!("{symbol}{name}")
                } else {
                    format!("{name}{symbol}")
                };
                match from {
                    Some(Kind::Number) => update,
                    Some(kind) => format!("{update} /* from {} */", kind.name()),
                    None => format!("dyn({update})"),
                }
            }
            ExprKind::Arith { op, left, right } => {
                format!(
                    "num.{}({}, {})",
                    op.name(),
                    self.expr(left),
                    self.expr(right)
                )
            }
            ExprKind::Concat { left, right } => {
                format!("str.concat({}, {})", self.expr(left), self.expr(right))
            }
            ExprKind::NumberCompare { op, left, right } => {
                format!(
                    "num.{}({}, {})",
                    op.name(),
                    self.expr(left),
                    self.expr(right)
                )
            }
            ExprKind::StringCompare { op, left, right } => {
                format!(
                    "str.{}({}, {})",
                    op.name(),
                    self.expr(left),
                    self.expr(right)
                )
            }
            ExprKind::Same {
                kind,
                negate,
                left,
                right,
            } => format!(
                "{}<{}>({}, {})",
                if *negate { "ne" } else { "eq" },
                kind.name(),
                self.expr(left),
                self.expr(right)
            ),
            ExprKind::Negate(operand) => format!("num.neg({})", self.expr(operand)),
            ExprKind::Not(operand) => format!("not({})", self.expr(operand)),
            ExprKind::TypeOf { from, value } => {
                format!("typeof<{}>({})", from.name(), self.expr(value))
            }
            ExprKind::Convert { to, from, value } => {
                format!("to_{}<{}>({})", to.name(), from.name(), self.expr(value))
            }
            ExprKind::Dynamic { op, operands } => {
                format!("dyn.{}({})", op.name(), self.list(operands))
            }
            ExprKind::Logical {
                op,
                test,
                left,
                right,
            } => match test {
                Some(kind) => format!(
                    "{}<{}>({}, {})",
                    op.name(),
                    kind.name(),
                    self.expr(left),
                    self.expr(right)
                ),
                None => format!(
                    "dyn.{}({}, {})",
                    op.name(),
                    self.expr(left),
                    self.expr(right)
                ),
            },
            ExprKind::Conditional {
                condition,
                then,
                otherwise,
            } => format!(
                "({} ? {} : {})",
                self.expr(condition),
                self.expr(then),
                self.expr(otherwise)
            ),
            ExprKind::Call { spec, args, extra } => {
                let name = self
                    .specs
                    .get(*spec)
                    .map_or_else(|| String::from("<missing>"), |spec| self.spec_name(spec));
                if extra.is_empty() {
                    format!("{name}({})", self.list(args))
                } else {
                    format!("{name}({} | extra: {})", self.list(args), self.list(extra))
                }
            }
            ExprKind::Unreachable(operands) => format!("unreachable({})", self.list(operands)),
            ExprKind::NewObject {
                keys,
                kinds,
                values,
            } => {
                let entries: Vec<String> = keys
                    .iter()
                    .zip(kinds)
                    .zip(values)
                    .map(|((key, kind), value)| {
                        let prefix = match kind {
                            crate::ast::PropKind::Data => "",
                            crate::ast::PropKind::Getter => "get ",
                            crate::ast::PropKind::Setter => "set ",
                            crate::ast::PropKind::Proto => "proto ",
                            crate::ast::PropKind::Spread => "...",
                            crate::ast::PropKind::CoverInit => "cover ",
                        };
                        format!("{prefix}{}: {}", self.key(key), self.expr(value))
                    })
                    .collect();
                format!("new {{{}}}", entries.join(", "))
            }
            ExprKind::NewArray(elements) => format!("new [{}]", self.list(elements)),
            ExprKind::GetProp { object, key } => {
                format!("get({}, {})", self.expr(object), self.key(key))
            }
            ExprKind::SetProp {
                object,
                key,
                op,
                value,
                ..
            } => {
                let operation =
                    op.map_or_else(|| String::from("set"), |op| format!("set.{}", op.name()));
                format!(
                    "{operation}({}, {}, {})",
                    self.expr(object),
                    self.key(key),
                    self.expr(value)
                )
            }
            ExprKind::IncrementProp {
                object,
                key,
                delta,
                prefix,
                ..
            } => {
                let symbol = if *delta > 0.0 { "inc" } else { "dec" };
                let order = if *prefix { "pre" } else { "post" };
                format!("{order}{symbol}({}, {})", self.expr(object), self.key(key))
            }
            ExprKind::Load { place, name } => format!("load({})", place_name(*place, name)),
            ExprKind::Store { place, name, value } => {
                format!("store({}, {})", place_name(*place, name), self.expr(value))
            }
            ExprKind::IncrementPlace {
                place,
                name,
                delta,
                prefix,
            } => {
                let symbol = if *delta > 0.0 { "inc" } else { "dec" };
                let order = if *prefix { "pre" } else { "post" };
                format!("{order}{symbol}({})", place_name(*place, name))
            }
            ExprKind::Closure { spec, captures, .. } => {
                let name = self
                    .specs
                    .get(*spec)
                    .map_or_else(|| String::from("<missing>"), |spec| self.spec_name(spec));
                let captures: Vec<String> = captures
                    .iter()
                    .map(|place| place_name(*place, ""))
                    .collect();
                format!("closure {name} [{}]", captures.join(", "))
            }
            ExprKind::Global(global) => global.name().to_owned(),
            ExprKind::Unbound(name) => format!("unbound({name})"),
            ExprKind::Fail(message) => format!("fail({message:?})"),
            ExprKind::Sequence(exprs) => format!("seq({})", self.list(exprs)),
            ExprKind::OptionalChain(inner) => format!("chain({})", self.expr(inner)),
            ExprKind::Optional(inner) => format!("{}?", self.expr(inner)),
            ExprKind::Delete { object, key, .. } => {
                format!("delete({}, {})", self.expr(object), self.key(key))
            }
            ExprKind::New { callee, args, .. } => {
                let args: Vec<String> = args.iter().map(|arg| self.expr(arg)).collect();
                format!("new {}({})", self.expr(callee), args.join(", "))
            }
            ExprKind::Class(class) => {
                let mut parts = vec![format!("constructor {}", self.expr(&class.constructor))];
                if let Some(extends) = &class.extends {
                    parts.insert(0, format!("extends {}", self.expr(extends)));
                }
                for member in &class.members {
                    let place = if member.is_static { "static " } else { "" };
                    parts.push(format!(
                        "{place}{} {}",
                        member.key,
                        self.expr(&member.value)
                    ));
                }
                if let Some(fields) = &class.fields {
                    parts.push(format!("fields {}", self.expr(fields)));
                }
                if let Some(fields) = &class.static_fields {
                    parts.push(format!("static fields {}", self.expr(fields)));
                }
                format!("class {{ {} }}", parts.join("; "))
            }
            ExprKind::SuperCall { args, .. } => {
                let args: Vec<String> = args.iter().map(|arg| self.expr(arg)).collect();
                format!("super({})", args.join(", "))
            }
            ExprKind::SuperMember { key, call, .. } => {
                let member = format!("super[{}]", self.key(key));
                match call {
                    Some((args, _)) => {
                        let args: Vec<String> = args.iter().map(|arg| self.expr(arg)).collect();
                        format!("{member}({})", args.join(", "))
                    }
                    None => member,
                }
            }
            ExprKind::Intrinsic { op, args } => {
                let args: Vec<String> = args.iter().map(|arg| self.expr(arg)).collect();
                format!("intrinsic {op:?}({})", args.join(", "))
            }
            ExprKind::InitFields { fields, this } => {
                format!("init fields({}, {})", self.expr(fields), self.expr(this))
            }
            ExprKind::DefineField { key, value, this } => {
                format!("define({}, {key:?}, {})", self.expr(this), self.expr(value))
            }
            ExprKind::FunctionObject { spec, .. } => {
                let name = self
                    .specs
                    .get(*spec)
                    .map_or_else(|| String::from("<missing>"), |spec| self.spec_name(spec));
                format!("function {name}")
            }
            ExprKind::This { value, strict } => {
                let check = if *strict { "" } else { ".checked" };
                format!("this{check}({})", self.expr(value))
            }
            ExprKind::CallValue { callee, args, .. } => {
                format!("call({}; {})", self.expr(callee), self.list(args))
            }
            ExprKind::CallMethod {
                object, key, args, ..
            } => format!(
                "call_method({}, {}; {})",
                self.expr(object),
                self.key(key),
                self.list(args)
            ),
        }
    }
}

fn place_name(place: Place, name: &str) -> String {
    match place {
        Place::Cell(local) => format!("cell {name}#{local}"),
        Place::Capture(index) => format!("capture {name}#{index}"),
        Place::Global(local) => format!("global {name}#{local}"),
    }
}
