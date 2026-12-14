// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `Math`.
//!
//! The functions ECMAScript defines exactly (`abs`, `floor`, `round`,
//! `sqrt`, `max`, `pow`'s special cases...) follow the specification to the
//! bit. The transcendental ones (`sin`, `exp`, `log`...) are
//! "implementation-approximated": they use Rust's, which may differ from
//! V8's in the last bit.

use std::cell::Cell;
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};

use super::{Args, Builtin, Member};
use crate::value::{self, JsValue};
use crate::{Error, ErrorKind};

pub(super) fn member(name: &str) -> Option<Member> {
    use std::f64::consts;
    let constant = match name {
        "E" => Some(consts::E),
        "LN10" => Some(consts::LN_10),
        "LN2" => Some(consts::LN_2),
        "LOG10E" => Some(consts::LOG10_E),
        "LOG2E" => Some(consts::LOG2_E),
        "PI" => Some(consts::PI),
        "SQRT1_2" => Some(consts::FRAC_1_SQRT_2),
        "SQRT2" => Some(consts::SQRT_2),
        _ => None,
    };
    if let Some(constant) = constant {
        return Some(Member::Number(constant));
    }
    Some(Member::Function(match name {
        "abs" => Builtin::MathAbs,
        "acos" => Builtin::MathAcos,
        "acosh" => Builtin::MathAcosh,
        "asin" => Builtin::MathAsin,
        "asinh" => Builtin::MathAsinh,
        "atan" => Builtin::MathAtan,
        "atanh" => Builtin::MathAtanh,
        "atan2" => Builtin::MathAtan2,
        "cbrt" => Builtin::MathCbrt,
        "clz32" => Builtin::MathClz32,
        "imul" => Builtin::MathImul,
        "ceil" => Builtin::MathCeil,
        "cos" => Builtin::MathCos,
        "cosh" => Builtin::MathCosh,
        "exp" => Builtin::MathExp,
        "expm1" => Builtin::MathExpm1,
        "floor" => Builtin::MathFloor,
        "fround" => Builtin::MathFround,
        "hypot" => Builtin::MathHypot,
        "log" => Builtin::MathLog,
        "log1p" => Builtin::MathLog1p,
        "log10" => Builtin::MathLog10,
        "log2" => Builtin::MathLog2,
        "max" => Builtin::MathMax,
        "min" => Builtin::MathMin,
        "pow" => Builtin::MathPow,
        "random" => Builtin::MathRandom,
        "round" => Builtin::MathRound,
        "sign" => Builtin::MathSign,
        "sin" => Builtin::MathSin,
        "sinh" => Builtin::MathSinh,
        "sqrt" => Builtin::MathSqrt,
        "tan" => Builtin::MathTan,
        "tanh" => Builtin::MathTanh,
        "trunc" => Builtin::MathTrunc,
        _ => return None,
    }))
}

pub(super) fn call(builtin: Builtin, cx: Args<'_>) -> Result<JsValue, Error> {
    let Args { invoke, args, .. } = cx;
    let count = args.len();
    // `ToNumber`, through the `valueOf` of an object that has one, a
    // date's included.
    let mut number = |index: usize| match args.get(index) {
        Some(arg) => super::convert::to_number(invoke, arg),
        None => Ok(f64::NAN),
    };
    let result = match builtin {
        Builtin::MathMax | Builtin::MathMin | Builtin::MathHypot => {
            // Every argument converts first, even after a NaN.
            let mut numbers = Vec::new();
            for index in 0..count {
                numbers.push(number(index)?);
            }
            if builtin == Builtin::MathHypot {
                hypot(&numbers)
            } else {
                extremum(&numbers, builtin == Builtin::MathMax)
            }
        }
        Builtin::MathPow => {
            let base = number(0)?;
            value::pow(base, number(1)?)
        }
        Builtin::MathAtan2 => {
            let y = number(0)?;
            y.atan2(number(1)?)
        }
        Builtin::MathImul => {
            let a = value::to_int32(number(0)?);
            let b = value::to_int32(number(1)?);
            f64::from(a.wrapping_mul(b))
        }
        Builtin::MathClz32 => f64::from(value::to_uint32(number(0)?).leading_zeros()),
        Builtin::MathRandom => random(),
        unary => {
            let x = number(0)?;
            match unary {
                Builtin::MathAbs => x.abs(),
                Builtin::MathAcos => x.acos(),
                Builtin::MathAcosh => x.acosh(),
                Builtin::MathAsin => x.asin(),
                Builtin::MathAsinh => x.asinh(),
                Builtin::MathAtan => x.atan(),
                Builtin::MathAtanh => x.atanh(),
                Builtin::MathCbrt => x.cbrt(),
                Builtin::MathCeil => x.ceil(),
                Builtin::MathCos => x.cos(),
                Builtin::MathCosh => x.cosh(),
                Builtin::MathExp => x.exp(),
                Builtin::MathExpm1 => x.exp_m1(),
                Builtin::MathFloor => x.floor(),
                Builtin::MathFround => f64::from(x as f32),
                Builtin::MathLog => x.ln(),
                Builtin::MathLog1p => x.ln_1p(),
                Builtin::MathLog10 => x.log10(),
                Builtin::MathLog2 => x.log2(),
                Builtin::MathRound => round(x),
                Builtin::MathSign => {
                    if x.is_nan() || x == 0.0 {
                        x
                    } else {
                        x.signum()
                    }
                }
                Builtin::MathSin => x.sin(),
                Builtin::MathSinh => x.sinh(),
                Builtin::MathSqrt => x.sqrt(),
                Builtin::MathTan => x.tan(),
                Builtin::MathTanh => x.tanh(),
                Builtin::MathTrunc => x.trunc(),
                _ => return Err(Error::new(ErrorKind::Internal, "not a Math function")),
            }
        }
    };
    Ok(JsValue::Number(result))
}

/// `Math.max` or `Math.min`: NaN wins, and `+0` is larger than `-0`.
fn extremum(numbers: &[f64], max: bool) -> f64 {
    let mut result = if max {
        f64::NEG_INFINITY
    } else {
        f64::INFINITY
    };
    for &number in numbers {
        if number.is_nan() {
            return f64::NAN;
        }
        let better = if max {
            number > result || (number == 0.0 && result == 0.0 && result.is_sign_negative())
        } else {
            number < result || (number == 0.0 && result == 0.0 && number.is_sign_negative())
        };
        if better {
            result = number;
        }
    }
    result
}

/// `Math.round`: halves round towards positive infinity, and the sign of a
/// zero result follows the argument.
fn round(x: f64) -> f64 {
    if !x.is_finite() || x == 0.0 {
        return x;
    }
    if x > 0.0 && x < 0.5 {
        return 0.0;
    }
    if (-0.5..0.0).contains(&x) {
        return -0.0;
    }
    let floor = x.floor();
    // `x - floor` is exact for these magnitudes.
    if x - floor >= 0.5 { floor + 1.0 } else { floor }
}

/// `Math.hypot`: an infinity wins over NaN; the sum is scaled by the
/// largest value and compensated, as V8 does.
fn hypot(numbers: &[f64]) -> f64 {
    if numbers.iter().any(|number| number.is_infinite()) {
        return f64::INFINITY;
    }
    if numbers.iter().any(|number| number.is_nan()) {
        return f64::NAN;
    }
    let max = numbers
        .iter()
        .fold(0.0f64, |max, number| max.max(number.abs()));
    if max == 0.0 {
        return 0.0;
    }
    let mut sum = 0.0;
    let mut compensation = 0.0;
    for number in numbers {
        let normalized = number.abs() / max;
        let summand = normalized * normalized - compensation;
        let preliminary = sum + summand;
        compensation = (preliminary - sum) - summand;
        sum = preliminary;
    }
    sum.sqrt() * max
}

thread_local! {
    static RANDOM: Cell<(u64, u64)> = const { Cell::new((0, 0)) };
}

/// `Math.random`: xorshift128+, seeded from the process's random hash keys.
fn random() -> f64 {
    RANDOM.with(|state| {
        let (mut s0, mut s1) = state.get();
        if s0 == 0 && s1 == 0 {
            let mut hasher = RandomState::new().build_hasher();
            hasher.write_u64(0x9e37_79b9_7f4a_7c15);
            s0 = hasher.finish() | 1;
            let mut hasher = RandomState::new().build_hasher();
            hasher.write_u64(s0);
            s1 = hasher.finish();
        }
        let mut x = s0;
        let y = s1;
        x ^= x << 23;
        x ^= x >> 17;
        x ^= y ^ (y >> 26);
        state.set((y, x));
        // The top 53 bits of the sum, scaled to [0, 1).
        (x.wrapping_add(y) >> 11) as f64 / (1u64 << 53) as f64
    })
}
