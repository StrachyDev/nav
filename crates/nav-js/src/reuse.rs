// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Reuses string specialisations, as `docs/dream.md` describes.
//!
//! With `function add(a, b) { return a + b; }` called as
//! `add("Hello! Here is a number: ", 354)`, the specialisation
//! `add<string, number>` only ever converts `b` to a string. When the
//! program also uses `add<string, string>`, the call can convert `354` itself
//! (here at compile time, to `"354"`) and use that specialisation instead,
//! so `add<string, number>` disappears.
//!
//! The rewrite is valid because only primitive arguments are converted:
//! converting a primitive to a string has no side effect and cannot throw, so
//! doing it at the call rather than at the use cannot be observed. Objects
//! and functions are never candidates, since their conversion may one day
//! call user code (`toString`), and specialisations that use closures are
//! skipped, since a closure may read the parameter through its cell.

use crate::infer::SpecId;
use crate::ir::{
    self, ExprKind, Spec, Stmt, Target, reachable, visit_mut, walk_exprs, walk_exprs_mut,
    walk_stmts,
};
use crate::types::{Kind, TypeSet};
use crate::value::Value;

struct Candidate {
    from: SpecId,
    param: usize,
    kind: Kind,
    into: SpecId,
}

/// Applies the rewrite until no candidate is left; returns how many
/// specialisations were replaced.
pub(crate) fn reuse_string_specializations(specs: &mut [Spec]) -> usize {
    let mut replaced = 0;
    while let Some(candidate) = find_candidate(specs) {
        redirect(specs, &candidate);
        replaced += 1;
    }
    replaced
}

fn find_candidate(specs: &[Spec]) -> Option<Candidate> {
    let live = reachable(specs);
    // The script, specialisation 0, is never a candidate.
    for (from, spec) in specs.iter().enumerate().skip(1) {
        // A closure may read a parameter through its cell, which this pass
        // does not follow.
        if !live[from] || spec.uses_closures() {
            continue;
        }
        for (param, ty) in spec.params.iter().enumerate() {
            let Some(kind) = ty.single() else {
                continue;
            };
            // Strings need no conversion; objects would need `ToPrimitive`,
            // which will call user code once functions exist.
            if kind.becomes_string() || !only_converted_to_string(spec, param, kind) {
                continue;
            }
            let into = specs.iter().enumerate().position(|(other, target)| {
                other != from
                    && live[other]
                    && target.func == spec.func
                    && target.ret == spec.ret
                    && target.params.len() == spec.params.len()
                    && target.params.iter().enumerate().all(|(index, ty)| {
                        if index == param {
                            *ty == TypeSet::STRING
                        } else {
                            *ty == spec.params[index]
                        }
                    })
            });
            if let Some(into) = into {
                return Some(Candidate {
                    from,
                    param,
                    kind,
                    into,
                });
            }
        }
    }
    None
}

/// Returns whether parameter `param`, of kind `kind`, is never assigned and
/// is read at least once, each time only to be converted to a string.
fn only_converted_to_string(spec: &Spec, param: usize, kind: Kind) -> bool {
    let mut written = false;
    walk_stmts(&spec.body, &mut |stmt| {
        if matches!(stmt, Stmt::Set { local, .. } if *local == param) {
            written = true;
        }
    });
    if written {
        return false;
    }
    let mut reads = 0;
    let mut other_use = false;
    walk_exprs(&spec.body, &mut |root| {
        inspect(root, param, kind, &mut reads, &mut other_use);
    });
    reads > 0 && !other_use
}

fn inspect(expr: &ir::Expr, param: usize, kind: Kind, reads: &mut usize, other_use: &mut bool) {
    match &expr.kind {
        ExprKind::Convert {
            to: Target::String,
            from,
            value,
        } if *from == kind && matches!(value.kind, ExprKind::Local(local) if local == param) => {
            *reads += 1;
            return;
        }
        ExprKind::Local(local) if *local == param => *other_use = true,
        ExprKind::Assign { local, .. } | ExprKind::Increment { local, .. } if *local == param => {
            *other_use = true;
        }
        _ => {}
    }
    expr.for_each_child(&mut |child| inspect(child, param, kind, reads, other_use));
}

/// Sends every call of `candidate.from` to `candidate.into`, converting the
/// argument at the call.
fn redirect(specs: &mut [Spec], candidate: &Candidate) {
    for spec in specs.iter_mut() {
        walk_exprs_mut(&mut spec.body, &mut |root| {
            visit_mut(root, &mut |expr| {
                if let ExprKind::Call {
                    spec: target, args, ..
                } = &mut expr.kind
                    && *target == candidate.from
                {
                    *target = candidate.into;
                    if let Some(arg) = args.get_mut(candidate.param) {
                        let original = std::mem::replace(arg, ir::constant(Value::Undefined));
                        *arg = ir::convert(Target::String, candidate.kind, original);
                    }
                }
            });
        });
    }
}
